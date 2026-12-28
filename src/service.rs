#![forbid(unsafe_code)]

use crate::archives::{
    ensure_default_document_groups, ensure_default_location_groups, ensure_default_locations,
    ensure_default_people_groups, extract_document_structure, extract_text_from_file,
    list_documents, list_locations, list_people_groups, load_location, search_documents,
    search_locations, summarize_file_info, summarize_with_ollama,
};
use crate::biometrics::FaceEngine;
use crate::canvas::{
    LexiconPair, apply_ocr_edit_to_archive, cleanup_stale_canvas_sessions, save_canvas_session,
};
use crate::config::{
    AUTO_GALLERY_MAX_IMAGES, AppConfig, MAX_AUTO_IMAGE_AGE_SECS, OLLAMA_UNIFORM_NUM_CTX,
    PERCEPTUAL_HASH_DISTANCE, is_image_ext,
};
use crate::conservation::{
    analyze_image_quality_and_conservation, enhance_archival_image_with_faces,
};
use crate::forensics::{
    analyze_authenticity, extract_file_metadata, fuse_visual_audit, register_checksum_entry,
    sha256_bytes, verify_archive_integrity,
};
use crate::jawi::{
    cross_validate_bilingual_signboard, decode_jawi_text, post_correct_jawi_ocr,
};
use crate::metadata::{
    format_identity_name, format_time_12h, merge_profile_metadata, normalize_alnum_lower,
    normalize_other_details, parse_proposed_metadata, profile_slug, public_other_details,
};
use crate::monitor::{ArchiveCounts, SystemMonitor};
use crate::ocr_pipeline::{analyze_layout_and_route, run_specialized_recognition_and_postcorrect};
use crate::queue::JobQueueBackend;
use crate::storage::StorageBackend;
use crate::vector_store::{FacePoint, VectorStore};
use crate::vision_ops::{
    build_ocr_document_chunks, encode_image_b64, hash_distance, perceptual_hash,
};
use chrono::Utc;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use walkdir::WalkDir;

#[derive(Clone, Debug)]
struct CacheEntry {
    hash: String,
    threshold: f32,
    matches_count: usize,
    matches: Vec<Value>,
    cached_from: String,
}

/// Per-photo structured visual metadata stored in `metadata.json["photo_meta"][filename]`.
/// Fail-closed: `guest_visible` defaults strictly to `false` when absent.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct PhotoMeta {
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub caption_ms: String,
    #[serde(default)]
    pub caption_en: String,
    #[serde(default)]
    pub guest_visible: bool,
    #[serde(default)]
    pub tagged_at: String,
}

/// Normalizes raw tag strings to lowercase `snake_case`, stripping punctuation and deduplicating.
pub fn normalize_photo_tags<S: AsRef<str>>(raw: &[S]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in raw {
        let mut s = String::new();
        let mut prev_us = false;
        for ch in item.as_ref().trim().to_ascii_lowercase().chars() {
            if ch.is_ascii_alphanumeric() {
                s.push(ch);
                prev_us = false;
            } else if matches!(ch, ' ' | '-' | '_' | '/') {
                if !s.is_empty() && !prev_us {
                    s.push('_');
                    prev_us = true;
                }
            }
        }
        let clean = s.trim_matches('_').to_string();
        if clean.len() >= 2 && seen.insert(clean.clone()) {
            out.push(clean);
        }
    }
    out
}

/// Parses optional `photo_meta` map from profile `metadata.json` (backward compatible when absent).
pub fn parse_photo_meta_map(metadata: &Map<String, Value>) -> BTreeMap<String, PhotoMeta> {
    let mut out = BTreeMap::new();
    if let Some(obj) = metadata.get("photo_meta").and_then(Value::as_object) {
        for (fname, val) in obj {
            if let Ok(mut pm) = serde_json::from_value::<PhotoMeta>(val.clone()) {
                pm.tags = normalize_photo_tags(&pm.tags);
                pm.caption_ms = pm.caption_ms.trim().to_string();
                pm.caption_en = pm.caption_en.trim().to_string();
                pm.tagged_at = pm.tagged_at.trim().to_string();
                out.insert(fname.clone(), pm);
            }
        }
    }
    out
}

/// Reads `ARKIB_STRICT_FACE_MODEL` env flag (default `false` so local demo continues
/// working until `models/w600k_mbf.onnx` is installed).
pub fn strict_face_model_enabled() -> bool {
    std::env::var("ARKIB_STRICT_FACE_MODEL")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Evaluates the strict biometric model guard. When `strict_mode` is enabled and the
/// engine is running in 768-D CLIP fallback mode (no dedicated 512-D face ONNX model loaded),
/// fails closed.
pub fn check_strict_face_model_guard(
    strict_mode: bool,
    fallback_active: bool,
) -> Result<(), String> {
    if strict_mode && fallback_active {
        return Err(
            "Face identification blocked by ARKIB_STRICT_FACE_MODEL=true: dedicated 512-D face model (models/glintr100.onnx or models/w600k_mbf.onnx) is missing; refusing silent 768-D CLIP fallback.".to_string(),
        );
    }
    Ok(())
}

pub struct ArkibService {
    pub cfg: AppConfig,
    pub engine: Arc<FaceEngine>,
    pub store: Arc<VectorStore>,
    pub location_store: Arc<VectorStore>,
    pub storage: Arc<StorageBackend>,
    pub queue: Arc<JobQueueBackend>,
    pub monitor: Arc<SystemMonitor>,
    pub http: reqwest::Client,
    id_cache: Mutex<Vec<CacheEntry>>,
    pub pending_lock: Mutex<()>,
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn file_latest_unix_secs(path: &Path) -> u64 {
    let Ok(meta) = fs::metadata(path) else {
        return 0;
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let atime = meta
        .accessed()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    mtime.max(atime)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn find_docker_binary() -> Option<PathBuf> {
    if let Ok(path_env) = std::env::var("PATH") {
        let name = if cfg!(windows) {
            "docker.exe"
        } else {
            "docker"
        };
        for dir in std::env::split_paths(&path_env) {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let candidates = [
        PathBuf::from(r"C:\Program Files\Docker\Docker\resources\bin\docker.exe"),
        PathBuf::from(r"C:\Program Files\Docker\Docker\resources\docker.exe"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn md_cell(s: &str) -> String {
    s.trim().replace('|', "\\|").replace(['\r', '\n'], " ")
}

fn format_profile_markdown(display_profile: &Value, photos_only: bool) -> String {
    let imgs = display_profile["images"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    if photos_only {
        return imgs
            .iter()
            .filter_map(|im| im["url"].as_str())
            .filter(|u| !u.is_empty())
            .map(|u| format!("![Original image]({u})"))
            .collect::<Vec<_>>()
            .join("\n\n");
    }

    let mut out = String::new();
    let fields = display_profile["public_fields"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !fields.is_empty() {
        out.push_str("| Field | Value |\n| :---: | :---: |\n");
        for f in &fields {
            let k = f["field"].as_str().unwrap_or("").trim();
            let v = f["value"].as_str().unwrap_or("").trim();
            if !k.is_empty() {
                out.push_str(&format!("| {} | {} |\n", md_cell(k), md_cell(v)));
            }
        }
    }

    if !imgs.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(
            "| Image | Description | Photograph by | Location | Date | Time |\n| :---: | :---: | :---: | :---: | :---: | :---: |\n",
        );
        for im in &imgs {
            let url = im["url"].as_str().unwrap_or("");
            if url.is_empty() {
                continue;
            }
            let desc = md_cell(im["description"].as_str().unwrap_or("Unknown"));
            let by = md_cell(im["photograph_by"].as_str().unwrap_or("Unknown"));
            let loc = md_cell(im["location"].as_str().unwrap_or("Unknown"));
            let date = md_cell(im["date"].as_str().unwrap_or("Unknown"));
            let time = md_cell(im["time"].as_str().unwrap_or("Unknown"));
            out.push_str(&format!(
                "| ![Original image]({url}) | {desc} | {by} | {loc} | {date} | {time} |\n"
            ));
        }
    }

    out.trim_end().to_string()
}

impl ArkibService {
    pub fn new(cfg: AppConfig) -> Result<Self, String> {
        let storage = Arc::new(StorageBackend::json_fallback(&cfg));
        let queue = Arc::new(JobQueueBackend::local_fallback());
        Self::new_with_backends(cfg, storage, queue)
    }

    #[allow(dead_code)]
    pub fn new_with_storage(
        cfg: AppConfig,
        storage: Arc<StorageBackend>,
    ) -> Result<Self, String> {
        let queue = Arc::new(JobQueueBackend::local_fallback());
        Self::new_with_backends(cfg, storage, queue)
    }

    pub fn new_with_backends(
        cfg: AppConfig,
        storage: Arc<StorageBackend>,
        queue: Arc<JobQueueBackend>,
    ) -> Result<Self, String> {
        ensure_default_location_groups(&cfg);
        ensure_default_locations(&cfg);
        ensure_default_people_groups(&cfg);
        ensure_default_document_groups(&cfg);
        crate::relations::seed_merdeka_1957_cluster(&cfg);
        let engine = Arc::new(FaceEngine::load(&cfg)?);
        let store = Arc::new(VectorStore::load_or_create_with_model(
            &cfg.vectors_file,
            engine.face_model_name(),
            engine.face_embedding_dim(),
        )?);
        let location_store = Arc::new(VectorStore::load_or_create_with_model(
            &cfg.location_vectors_file,
            "clip_vit_b32_768",
            768,
        )?);
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(90))
            .build()
            .map_err(|e| format!("HTTP client build error: {e}"))?;
        let monitor = Arc::new(SystemMonitor::new());
        let svc = Self {
            cfg,
            engine,
            store,
            location_store,
            storage,
            queue,
            monitor,
            http,
            id_cache: Mutex::new(Vec::new()),
            pending_lock: Mutex::new(()),
        };
        if let Some(warn) = svc.store.mismatch_warning() {
            eprintln!("[ArkibVision] {warn}");
            eprintln!(
                "[ArkibVision] Auto-reindexing enrolled faces for {} ({}-D)...",
                svc.engine.face_model_name(),
                svc.engine.face_embedding_dim()
            );
            match svc.reindex_faces_from_originals() {
                Ok(summary) => eprintln!("[ArkibVision] Face re-index complete: {summary}"),
                Err(err) => eprintln!("[ArkibVision] Auto-reindex skipped: {err}"),
            }
        }
        Ok(svc)
    }

    pub fn verify_admin(&self, provided_key: &str) -> bool {
        let k = provided_key.trim();
        !k.is_empty() && constant_time_eq(k, &self.cfg.admin_key)
    }

    pub fn clear_identification_cache(&self) {
        self.id_cache.lock().expect("cache lock").clear();
    }

    fn cached_identification(&self, image_path: &Path, threshold: f32) -> Option<Value> {
        let img_hash = perceptual_hash(image_path).ok()?;
        let guard = self.id_cache.lock().expect("cache lock");
        for entry in guard.iter() {
            if (entry.threshold - threshold).abs() < 1e-6
                && hash_distance(&img_hash, &entry.hash) <= PERCEPTUAL_HASH_DISTANCE
            {
                return Some(json!({
                    "matches_count": entry.matches_count,
                    "matches": entry.matches,
                    "cached_from": entry.cached_from,
                    "file": image_path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                    "deduplicated": true,
                }));
            }
        }
        None
    }

    fn cache_identification(&self, image_path: &Path, threshold: f32, matches: &[Value]) {
        let Ok(img_hash) = perceptual_hash(image_path) else {
            return;
        };
        let mut guard = self.id_cache.lock().expect("cache lock");
        guard.push(CacheEntry {
            hash: img_hash,
            threshold,
            matches_count: matches.len(),
            matches: matches.to_vec(),
            cached_from: image_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string(),
        });
        if guard.len() > 128 {
            let excess = guard.len() - 128;
            guard.drain(0..excess);
        }
    }

    fn latest_uploaded_image(&self) -> (Option<PathBuf>, bool) {
        if let Some(docker_bin) = find_docker_binary() {
            let mongo_container = std::env::var("LIBRECHAT_MONGO_CONTAINER")
                .unwrap_or_else(|_| "chat-mongodb".to_string());
            let mongo_db =
                std::env::var("LIBRECHAT_MONGO_DB").unwrap_or_else(|_| "LibreChat".to_string());
            let query = r#"db.messages.find({"files.0.type":/image/},{files:1,createdAt:1}).sort({createdAt:-1}).limit(1).forEach(x=>print(JSON.stringify(x)))"#;
            if let Ok(output) = Command::new(docker_bin)
                .args([
                    "exec",
                    &mongo_container,
                    "mongosh",
                    &mongo_db,
                    "--quiet",
                    "--eval",
                    query,
                ])
                .output()
                && output.status.success()
            {
                let stdout = String::from_utf8_lossy(&output.stdout);
                for line in stdout.lines().rev() {
                    if let Ok(record) = serde_json::from_str::<Value>(line)
                        && let Some(stored) = record
                            .get("files")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(|f| f.get("filepath"))
                            .and_then(Value::as_str)
                    {
                        let cand = if let Some(rest) = stored.strip_prefix("/images/") {
                            self.cfg.librechat_dir.join("images").join(rest)
                        } else if let Some(rest) = stored.strip_prefix("/uploads/") {
                            self.cfg.librechat_dir.join("uploads").join(rest)
                        } else {
                            PathBuf::from(stored)
                        };
                        if is_image_ext(&cand) && cand.is_file() {
                            return (Some(cand), true);
                        }
                    }
                }
            }
        }

        let mut best: Option<(u64, PathBuf)> = None;
        for folder in &self.cfg.image_dirs {
            if !folder.is_dir() {
                continue;
            }
            for entry in WalkDir::new(folder)
                .into_iter()
                .filter_entry(|e| {
                    if e.file_type().is_dir() {
                        let name = e.file_name().to_str().unwrap_or("");
                        !matches!(
                            name,
                            "profile-gallery"
                                | "ocr-chunks"
                                | "identity-gallery"
                                | "location-gallery"
                                | "document-gallery"
                                | "enhanced"
                        )
                    } else {
                        true
                    }
                })
                .flatten()
            {
                let p = entry.path();
                if entry.file_type().is_file() && is_image_ext(p) {
                    let ts = file_latest_unix_secs(p);
                    if best.as_ref().is_none_or(|(b_ts, _)| ts > *b_ts) {
                        best = Some((ts, p.to_path_buf()));
                    }
                }
            }
        }
        (best.map(|(_, p)| p), false)
    }

    pub fn resolve_image_path(&self, image_path: &str) -> Result<PathBuf, String> {
        let cleaned = image_path.trim().trim_matches('"').trim_matches('\'');
        let lower = cleaned.to_ascii_lowercase();
        let is_placeholder = cleaned.is_empty()
            || matches!(
                lower.as_str(),
                "latest"
                    | "uploaded"
                    | "image"
                    | "chat_image"
                    | "attached"
                    | "attachment"
                    | "current"
                    | "file"
                    | "photo"
                    | "picture"
                    | "image.jpg"
                    | "image.jpeg"
                    | "image.png"
                    | "photo.jpg"
                    | "photo.png"
                    | "upload.jpg"
                    | "upload.png"
                    | "uploaded_image.jpg"
                    | "uploaded_image.png"
                    | "attached_image.jpg"
                    | "attached_image.png"
                    | "input.jpg"
                    | "input.png"
                    | "gambar"
                    | "gambar.jpg"
                    | "gambar.jpeg"
                    | "gambar.png"
                    | "foto"
                    | "foto.jpg"
                    | "foto.png"
                    | "fail"
                    | "dokumen"
                    | "lampiran"
            );

        if !is_placeholder {
            let cand = PathBuf::from(cleaned);
            if cand.is_file() {
                return Ok(cand);
            }
            let local = self.cfg.project_root.join(cleaned);
            if local.is_file() {
                return Ok(local);
            }
            if let Some(fname) = cand.file_name().and_then(|s| s.to_str()) {
                for folder in &self.cfg.image_dirs {
                    if !folder.is_dir() {
                        continue;
                    }
                    for entry in WalkDir::new(folder).into_iter().flatten() {
                        if entry.file_type().is_file() && entry.file_name().to_str() == Some(fname)
                        {
                            return Ok(entry.into_path());
                        }
                    }
                }
            }
            // If the model invented a filename (e.g. "document.jpg" or "/tmp/photo.png")
            // while the user actually uploaded an image in chat, gracefully fall back to the
            // latest chat attachment instead of failing with a confusing "file not found" error!
        }

        let (latest, from_chat) = self.latest_uploaded_image();
        if let Some(path) = latest {
            let age = now_unix_secs().saturating_sub(file_latest_unix_secs(&path));
            if from_chat || age <= MAX_AUTO_IMAGE_AGE_SECS {
                return Ok(path);
            }
            if !is_placeholder {
                return Err(format!(
                    "Could not find '{image_path}' and no newly uploaded image was detected. Please attach the image directly in your message."
                ));
            }
            return Err(
                "No newly uploaded image was detected in this message. Please attach or re-upload your image and try again.".to_string(),
            );
        }

        if !is_placeholder {
            return Err(format!(
                "Could not find '{image_path}'. Please attach the image or file directly in the chat."
            ));
        }

        Err(
            "No image attachment was found in this message. Please attach an image and try again."
                .to_string(),
        )
    }

    pub fn canonical_identity(&self, identity: &str) -> String {
        let clean = format_identity_name(identity);
        if clean.is_empty() || !self.cfg.profile_dir.is_dir() {
            return clean;
        }
        let norm_target = normalize_alnum_lower(&clean);
        let mut matches = Vec::new();
        let mut fuzzy = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.cfg.profile_dir) {
            for entry in entries.flatten() {
                let meta_path = entry.path().join("metadata.json");
                if let Ok(text) = fs::read_to_string(&meta_path)
                    && let Ok(val) = serde_json::from_str::<Value>(&text)
                    && let Some(stored) = val.get("identity").and_then(Value::as_str)
                {
                    let stored = stored.trim();
                    if stored.is_empty() {
                        continue;
                    }
                    if stored.eq_ignore_ascii_case(&clean) {
                        matches.push(stored.to_string());
                    } else if !norm_target.is_empty()
                        && normalize_alnum_lower(stored) == norm_target
                    {
                        fuzzy.push(stored.to_string());
                    }
                }
            }
        }
        let pool = if !matches.is_empty() { matches } else { fuzzy };
        if pool.is_empty() {
            return clean;
        }
        if let Some(exact) = pool.iter().find(|n| *n == &clean) {
            return exact.clone();
        }
        pool.iter()
            .find(|n| n.chars().next().is_some_and(char::is_uppercase))
            .cloned()
            .unwrap_or_else(|| pool[0].clone())
    }

    pub fn sync_profile_folder(&self, identity: &str, source_image: Option<&Path>) {
        let slug = profile_slug(identity);
        if slug.is_empty() {
            return;
        }
        let pdir = self.cfg.profile_dir.join(&slug);
        let images_dir = pdir.join("images");
        let web_dir = self.cfg.profile_web_dir.join(&slug);
        let _ = fs::create_dir_all(&images_dir);
        let _ = fs::create_dir_all(&web_dir);

        let metadata_path = pdir.join("metadata.json");
        let mut existing_meta: Map<String, Value> = fs::read_to_string(&metadata_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        let mut existing_images: Vec<Map<String, Value>> = Vec::new();
        if let Some(arr) = existing_meta.get("images").and_then(Value::as_array) {
            for item in arr {
                let Some(mut obj) = item.as_object().cloned() else {
                    continue;
                };
                let target_name = obj
                    .get("profile_path")
                    .or_else(|| obj.get("filename"))
                    .and_then(Value::as_str)
                    .and_then(|s| Path::new(s).file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if !target_name.is_empty() {
                    let profile_file = images_dir.join(&target_name);
                    let web_file = web_dir.join(&target_name);
                    if profile_file.is_file() && !web_file.is_file() {
                        let _ = fs::copy(&profile_file, &web_file);
                    }
                    obj.insert(
                        "profile_path".to_string(),
                        Value::String(format!("profiles/{slug}/images/{target_name}")),
                    );
                    obj.insert(
                        "url".to_string(),
                        Value::String(format!(
                            "{}/images/profile-gallery/{slug}/{target_name}",
                            self.cfg.librechat_url
                        )),
                    );
                }
                existing_images.push(obj);
            }
        }

        if let Some(src) = source_image
            && src.is_file()
            && let Some(src_name) = src.file_name().and_then(|s| s.to_str())
        {
            let target_name = format!("{:02}_{src_name}", existing_images.len() + 1);
            let profile_target = images_dir.join(&target_name);
            let web_target = web_dir.join(&target_name);
            if !profile_target.is_file() {
                let _ = fs::copy(src, &profile_target);
                if let Ok(bytes) = fs::read(&profile_target) {
                    register_checksum_entry(
                        &self.cfg.checksum_manifest_file,
                        &profile_target,
                        &sha256_bytes(&bytes),
                        bytes.len() as u64,
                    );
                }
            }
            if !web_target.is_file() {
                let _ = fs::copy(src, &web_target);
            }
            let rel = format!("profiles/{slug}/images/{target_name}");
            let already = existing_images
                .iter()
                .any(|m| m.get("profile_path").and_then(Value::as_str) == Some(rel.as_str()));
            if !already {
                let mut entry = Map::new();
                entry.insert("filename".to_string(), Value::String(src_name.to_string()));
                entry.insert("profile_path".to_string(), Value::String(rel));
                entry.insert(
                    "url".to_string(),
                    Value::String(format!(
                        "{}/images/profile-gallery/{slug}/{target_name}",
                        self.cfg.librechat_url
                    )),
                );
                existing_images.push(entry);
            }
        }

        let vector_count = self.store.count_by_identity(identity);
        existing_meta.insert("identity".to_string(), Value::String(identity.to_string()));
        existing_meta
            .entry("database".to_string())
            .or_insert_with(|| Value::String("arkib_vectors".to_string()));
        existing_meta.insert("vector_count".to_string(), json!(vector_count));
        existing_meta.insert(
            "stored_original_image_count".to_string(),
            json!(existing_images.len()),
        );
        existing_meta.insert(
            "images".to_string(),
            Value::Array(existing_images.into_iter().map(Value::Object).collect()),
        );
        if let Ok(pretty) = serde_json::to_string_pretty(&Value::Object(existing_meta)) {
            let _ = fs::write(&metadata_path, pretty);
        }
    }

    fn maybe_save_recognized_image(&self, identity: &str, image_path: &Path, score: f32) -> bool {
        if identity.is_empty()
            || identity == "Unknown"
            || score < self.engine.auto_gallery_threshold()
        {
            return false;
        }
        let images_dir = self
            .cfg
            .profile_dir
            .join(profile_slug(identity))
            .join("images");
        let existing_files: Vec<PathBuf> = fs::read_dir(&images_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && is_image_ext(p))
            .collect();
        if existing_files.len() >= AUTO_GALLERY_MAX_IMAGES {
            return false;
        }
        let Ok(new_hash) = perceptual_hash(image_path) else {
            return false;
        };
        for existing in existing_files {
            if let Ok(ex_hash) = perceptual_hash(&existing)
                && hash_distance(&new_hash, &ex_hash) <= PERCEPTUAL_HASH_DISTANCE
            {
                return false;
            }
        }
        self.sync_profile_folder(identity, Some(image_path));
        true
    }

    pub fn public_profile_display(&self, canonical: &str) -> Option<Value> {
        let slug = profile_slug(canonical);
        let meta_path = self.cfg.profile_dir.join(&slug).join("metadata.json");
        let text = fs::read_to_string(&meta_path).ok()?;
        let profile = serde_json::from_str::<Value>(&text).ok()?;

        let public_details = public_other_details(profile.get("other_details"));
        let identity_name = profile
            .get("identity")
            .and_then(Value::as_str)
            .unwrap_or(canonical)
            .to_string();

        let mut public_fields = vec![json!({ "field": "Name", "value": identity_name })];
        if let Some(grp) = profile
            .get("group")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            public_fields.push(json!({ "field": "Group", "value": grp }));
        }
        for (k, v) in &public_details {
            public_fields.push(json!({ "field": k, "value": v }));
        }

        let def_desc = profile
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        let def_by = profile
            .get("photograph_by")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        let def_loc = profile
            .get("location")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        let def_date = profile
            .get("date")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        let def_time = profile
            .get("time")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");

        let encode_url_seg = |seg: &str| -> String {
            let mut out = String::with_capacity(seg.len());
            for b in seg.as_bytes() {
                match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        out.push(*b as char);
                    }
                    _ => {
                        out.push_str(&format!("%{:02X}", b));
                    }
                }
            }
            out
        };

        let images_dir = self.cfg.profile_dir.join(&slug).join("images");
        let port = self.cfg.port;
        let mut images = Vec::new();
        if let Some(arr) = profile.get("images").and_then(Value::as_array) {
            for item in arr {
                let raw_name = item
                    .get("profile_path")
                    .or_else(|| item.get("filename"))
                    .and_then(Value::as_str)
                    .and_then(|s| Path::new(s).file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let url = if !raw_name.is_empty() && images_dir.join(&raw_name).is_file() {
                    format!(
                        "http://localhost:{port}/media/profile-images/{}/{}",
                        encode_url_seg(&slug),
                        encode_url_seg(&raw_name)
                    )
                } else {
                    match item.get("url").and_then(Value::as_str) {
                        Some(u) if !u.is_empty() => u.to_string(),
                        _ => continue,
                    }
                };
                let pick = |key: &str, fallback: &str| -> String {
                    item.get(key)
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(fallback)
                        .to_string()
                };
                images.push(json!({
                    "filename": item.get("filename").cloned().unwrap_or(Value::Null),
                    "url": url,
                    "description": pick("description", def_desc),
                    "photograph_by": pick("photograph_by", def_by),
                    "location": pick("location", def_loc),
                    "date": pick("date", def_date),
                    "time": format_time_12h(&pick("time", def_time)),
                }));
            }
        }

        Some(json!({
            "name": identity_name,
            "public_fields": public_fields,
            "public_other_details": Value::Object(public_details),
            "images": images,
        }))
    }

    // ─── Core Biometric Operations ──────────────────────────────────────────

    fn recognize_path(&self, path: &Path, threshold: f32) -> Result<Vec<Value>, String> {
        check_strict_face_model_guard(
            strict_face_model_enabled(),
            self.engine.is_face_model_fallback_active(),
        )?;
        let faces = self.engine.extract_features_from_path(path)?;
        let mut out = Vec::with_capacity(faces.len());
        for face in faces {
            if face.embedding.is_empty() {
                out.push(json!({
                    "box": face.box_xywh,
                    "identity": "Unknown",
                    "confidence": 0.0,
                    "crop_path": Value::Null,
                    "reason": "face too small for reliable embedding",
                }));
                continue;
            }
            let hits = self.store.search(&face.embedding, 1);
            if let Some(hit) = hits.first()
                && hit.score >= threshold
            {
                eprintln!(
                    "[ArkibVision][face_id] Matched face (model={}, candidate='{}' score={:.4} >= threshold={:.2})",
                    self.engine.face_model_name(),
                    hit.point.identity,
                    hit.score,
                    threshold
                );
                out.push(json!({
                    "box": face.box_xywh,
                    "identity": hit.point.identity,
                    "confidence": (f64::from(hit.score) * 10000.0).round() / 10000.0,
                    "crop_path": if hit.point.crop_path.is_empty() { Value::Null } else { Value::String(hit.point.crop_path.clone()) },
                }));
            } else {
                if let Some(best) = hits.first() {
                    eprintln!(
                        "[ArkibVision][face_id] Unmatched face (model={}, closest candidate: '{}' score={:.4} < threshold={:.2})",
                        self.engine.face_model_name(),
                        best.point.identity,
                        best.score,
                        threshold
                    );
                }
                out.push(json!({
                    "box": face.box_xywh,
                    "identity": "Unknown",
                    "confidence": 0.0,
                    "crop_path": Value::Null,
                }));
            }
        }
        Ok(out)
    }

    fn learn_bytes(
        &self,
        image_bytes: &[u8],
        threshold: f32,
        filename: Option<&str>,
    ) -> Result<Value, String> {
        let saved_orig = if let Some(fname) = filename {
            let unique = format!("{}_{fname}", Uuid::new_v4().simple());
            let _ = fs::write(
                self.cfg.store_faces_dir.join("originals").join(&unique),
                image_bytes,
            );
            unique
        } else {
            String::new()
        };

        let faces = self.engine.extract_features_from_bytes(image_bytes)?;
        if faces.is_empty() {
            return Ok(json!({ "new_faces": 0, "known_faces": 0, "details": [] }));
        }

        // Phase 1: Search all faces before inserting (prevents batch cross-contamination).
        enum Decision {
            Skipped,
            Known(String, f32, String),
            New,
        }
        let mut decisions = Vec::with_capacity(faces.len());
        for face in &faces {
            if face.embedding.is_empty() {
                decisions.push(Decision::Skipped);
                continue;
            }
            let hits = self.store.search(&face.embedding, 1);
            if let Some(hit) = hits.first()
                && hit.score >= threshold
            {
                decisions.push(Decision::Known(
                    hit.point.identity.clone(),
                    hit.score,
                    hit.point.crop_path.clone(),
                ));
            } else {
                decisions.push(Decision::New);
            }
        }

        // Phase 2: Insert new faces.
        let mut new_faces = 0usize;
        let mut known_faces = 0usize;
        let mut details = Vec::new();
        for (face, decision) in faces.into_iter().zip(decisions) {
            match decision {
                Decision::Skipped => {
                    details.push(json!({
                        "status": "skipped",
                        "box": face.box_xywh,
                        "reason": "face too small for reliable embedding",
                    }));
                }
                Decision::Known(identity, score, matched_crop) => {
                    let crop_name = format!(
                        "{identity}_{}.jpg",
                        &Uuid::new_v4().simple().to_string()[..4]
                    );
                    let _ = fs::write(
                        self.cfg.store_faces_dir.join("crops").join(&crop_name),
                        &face.face_crop_jpeg,
                    );
                    known_faces += 1;
                    details.push(json!({
                        "status": "known",
                        "identity": identity,
                        "confidence": score,
                        "matched_crop_path": if matched_crop.is_empty() { Value::Null } else { Value::String(matched_crop) },
                    }));
                }
                Decision::New => {
                    let short = Uuid::new_v4().simple().to_string();
                    let new_identity = format!("Person_{}", &short[..8]);
                    let crop_name = format!("{new_identity}_{}.jpg", &short[8..12]);
                    let crop_rel = format!("crops/{crop_name}");
                    let _ = fs::write(
                        self.cfg.store_faces_dir.join("crops").join(&crop_name),
                        &face.face_crop_jpeg,
                    );
                    let pt = FacePoint::new(
                        Uuid::new_v4().to_string(),
                        new_identity.clone(),
                        saved_orig.clone(),
                        crop_rel,
                        face.embedding,
                    );
                    self.store.upsert(pt)?;
                    new_faces += 1;
                    details.push(json!({
                        "status": "new",
                        "identity": new_identity,
                        "confidence": 0.0,
                    }));
                }
            }
        }

        Ok(json!({
            "new_faces": new_faces,
            "known_faces": known_faces,
            "details": details,
        }))
    }

    // ─── Pending Requests Queue ─────────────────────────────────────────────

    pub fn load_pending_requests(&self) -> Map<String, Value> {
        let _guard = self.pending_lock.lock().expect("pending lock");
        fs::read_to_string(&self.cfg.pending_file)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    fn save_pending_requests_unlocked(&self, reqs: &Map<String, Value>) {
        if let Ok(text) = serde_json::to_string_pretty(&Value::Object(reqs.clone())) {
            let _ = fs::write(&self.cfg.pending_file, text);
        }
    }

    fn append_audit_history(&self, entry: &Value) {
        let history_path = self.cfg.pending_dir.join("history.jsonl");
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&history_path)
            && let Ok(line) = serde_json::to_string(entry)
        {
            let _ = writeln!(file, "{line}");
        }
    }

    fn cleanup_staged_request_images(&self, req_id: &str) {
        if let Ok(entries) = fs::read_dir(&self.cfg.pending_images_dir) {
            let prefix = format!("{req_id}_");
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with(&prefix))
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }

    /// Stages a Guest OCR transcription edit (`ocr_correction`) for Admin approval without touching `documents/` or the FST lexicon.
    #[allow(clippy::too_many_arguments)]
    pub fn stage_ocr_correction_request(
        &self,
        session_id: &str,
        document_slug: Option<&str>,
        document_title: Option<&str>,
        edited_jawi_text: &str,
        edited_rumi_text: &str,
        lexicon_suggestions: &[LexiconPair],
        notes: &str,
    ) -> Value {
        let req_id = format!(
            "REQ-{}",
            Uuid::new_v4().simple().to_string()[..8].to_uppercase()
        );
        let now = Utc::now().to_rfc3339();
        let display_name = document_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| document_slug.map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or("Jawi OCR Correction");
        let entry = json!({
            "request_id": req_id,
            "type": "ocr_correction",
            "identity": display_name,
            "session_id": session_id,
            "document_slug": document_slug,
            "document_title": document_title,
            "edited_jawi_text": edited_jawi_text,
            "edited_rumi_text": edited_rumi_text,
            "lexicon_suggestions": lexicon_suggestions,
            "notes": notes,
            "submitted_by": "guest",
            "submitted_at": now,
            "status": "pending",
        });
        {
            let _guard = self.pending_lock.lock().expect("pending lock");
            let mut reqs = fs::read_to_string(&self.cfg.pending_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            reqs.insert(req_id.clone(), entry.clone());
            self.save_pending_requests_unlocked(&reqs);
        }
        self.append_audit_history(&entry);
        json!({
            "status": "staged_for_admin_review",
            "request_id": req_id,
            "type": "ocr_correction",
            "is_admin": false,
            "message": format!("OCR correction request {req_id} has been submitted for Admin approval."),
        })
    }

    /// Stages a Guest Canvas enrollment (`face_enrollment`) strictly into `pending_requests/staged/`
    /// and `requests.json` (never writing directly to `arkib_vectors.json` or `profiles/`).
    pub fn stage_canvas_enrollment_request(
        &self,
        identity: &str,
        image_path: &Path,
        proposed_metadata: Map<String, Value>,
        notes: &str,
    ) -> Value {
        let clean = self.canonical_identity(identity);
        let req_id = format!(
            "REQ-{}",
            Uuid::new_v4().simple().to_string()[..8].to_uppercase()
        );
        let ext = image_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg");
        let staged_dir = self.cfg.pending_dir.join("staged");
        let _ = fs::create_dir_all(&staged_dir);
        let staged_source = staged_dir.join(format!("{req_id}_source.{ext}"));
        let _ = fs::copy(image_path, &staged_source);
        // Mirror into pending_images_dir so existing Admin Portal `/admin/images/source/<req_id>` renders cleanly.
        let mirror_source = self
            .cfg
            .pending_images_dir
            .join(format!("{req_id}_source.{ext}"));
        let _ = fs::copy(image_path, &mirror_source);

        let staged_crop = if let Ok((crop_bytes, _)) = self.engine.primary_face_bytes(image_path) {
            let cp = self
                .cfg
                .pending_images_dir
                .join(format!("{req_id}_crop.jpg"));
            let _ = fs::write(&cp, crop_bytes);
            cp.to_string_lossy().to_string()
        } else {
            String::new()
        };

        let now = Utc::now().to_rfc3339();
        let entry = json!({
            "request_id": req_id,
            "type": "face_enrollment",
            "identity": clean,
            "staged_image_path": staged_source.to_string_lossy(),
            "staged_crop_path": staged_crop,
            "proposed_metadata": Value::Object(proposed_metadata.clone()),
            "notes": notes,
            "submitted_by": "guest",
            "submitted_at": now,
            "status": "pending",
        });
        {
            let _guard = self.pending_lock.lock().expect("pending lock");
            let mut reqs = fs::read_to_string(&self.cfg.pending_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            reqs.insert(req_id.clone(), entry.clone());
            self.save_pending_requests_unlocked(&reqs);
        }
        self.append_audit_history(&entry);
        json!({
            "status": "staged_for_admin_review",
            "request_id": req_id,
            "type": "face_enrollment",
            "identity": clean,
            "is_admin": false,
            "proposed_metadata": Value::Object(proposed_metadata),
            "message": format!("Enrollment request {req_id} for '{clean}' has been submitted for Admin approval."),
        })
    }

    fn create_metadata_update_request(
        &self,
        identity: &str,
        proposed_metadata: Map<String, Value>,
        notes: &str,
    ) -> Value {
        let clean = self.canonical_identity(identity);
        let req_id = format!(
            "REQ-{}",
            Uuid::new_v4().simple().to_string()[..8].to_uppercase()
        );
        let now = Utc::now().to_rfc3339();
        let entry = json!({
            "request_id": req_id,
            "type": "metadata_update",
            "identity": clean,
            "proposed_metadata": Value::Object(proposed_metadata.clone()),
            "notes": notes,
            "submitted_by": "guest",
            "submitted_at": now,
            "status": "pending",
        });
        {
            let _guard = self.pending_lock.lock().expect("pending lock");
            let mut reqs = fs::read_to_string(&self.cfg.pending_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            reqs.insert(req_id.clone(), entry);
            self.save_pending_requests_unlocked(&reqs);
        }
        json!({
            "status": "staged_for_admin_review",
            "request_id": req_id,
            "type": "metadata_update",
            "identity": clean,
            "proposed_metadata": Value::Object(proposed_metadata),
            "message": format!("Metadata update request {req_id} for '{clean}' has been staged for Admin Portal review."),
        })
    }

    fn create_enrollment_request(
        &self,
        identity: &str,
        image_path: &Path,
        proposed_metadata: Map<String, Value>,
        notes: &str,
    ) -> Value {
        let clean = self.canonical_identity(identity);
        // Check if face already matches an enrolled person -> auto-route to metadata update!
        if let Ok(existing) =
            self.recognize_path(image_path, self.engine.default_identify_threshold())
        {
            let matched: Vec<&str> = existing
                .iter()
                .filter_map(|m| m.get("identity").and_then(Value::as_str))
                .filter(|&id| id != "Unknown")
                .collect();
            if !matched.is_empty() && !proposed_metadata.is_empty() {
                return self.create_metadata_update_request(matched[0], proposed_metadata, notes);
            }
        }

        let req_id = format!(
            "REQ-{}",
            Uuid::new_v4().simple().to_string()[..8].to_uppercase()
        );
        let ext = image_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg");
        let staged_source = self
            .cfg
            .pending_images_dir
            .join(format!("{req_id}_source.{ext}"));
        let _ = fs::copy(image_path, &staged_source);

        let staged_crop = if let Ok((crop_bytes, _)) = self.engine.primary_face_bytes(image_path) {
            let cp = self
                .cfg
                .pending_images_dir
                .join(format!("{req_id}_primary.jpg"));
            let _ = fs::write(&cp, crop_bytes);
            Some(cp.to_string_lossy().to_string())
        } else {
            None
        };

        let now = Utc::now().to_rfc3339();
        let entry = json!({
            "request_id": req_id,
            "type": "enrollment",
            "identity": clean,
            "staged_image_path": staged_source.to_string_lossy(),
            "staged_crop_path": staged_crop,
            "proposed_metadata": Value::Object(proposed_metadata.clone()),
            "notes": notes,
            "submitted_by": "guest",
            "submitted_at": now,
            "status": "pending",
        });
        {
            let _guard = self.pending_lock.lock().expect("pending lock");
            let mut reqs = fs::read_to_string(&self.cfg.pending_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            reqs.insert(req_id.clone(), entry);
            self.save_pending_requests_unlocked(&reqs);
        }
        json!({
            "status": "staged_for_admin_review",
            "request_id": req_id,
            "type": "enrollment",
            "identity": clean,
            "proposed_metadata": Value::Object(proposed_metadata),
            "message": format!("Enrollment request {req_id} for '{clean}' has been staged for Admin Portal review."),
        })
    }

    // ─── Visual Attribute Search (visual_index.json + Ollama fallback) ──────

    async fn match_images_via_ollama(
        &self,
        entries: &[(Value, PathBuf)],
        query: &str,
    ) -> Vec<Value> {
        if entries.is_empty() {
            return Vec::new();
        }
        let mut images_b64 = Vec::with_capacity(entries.len());
        for (_, p) in entries {
            let Ok(b64) = encode_image_b64(p, 320) else {
                return Vec::new();
            };
            images_b64.push(b64);
        }
        let n = images_b64.len();
        let body = json!({
            "model": self.cfg.vision_model,
            "stream": false,
            "think": false,
            "keep_alive": "30m",
            "options": { "temperature": 0, "num_predict": 32, "num_ctx": OLLAMA_UNIFORM_NUM_CTX },
            "messages": [{
                "role": "user",
                "content": format!(
                    "You are given {n} numbered photo(s) in order from 1 to {n}. Which photo number(s) match the request: '{query}'? Reply ONLY with the matching number(s) separated by commas (e.g. 1 or 1, 3), or NONE."
                ),
                "images": images_b64,
            }],
        });
        let Ok(resp) = self
            .http
            .post(&self.cfg.ollama_url)
            .json(&body)
            .send()
            .await
        else {
            return Vec::new();
        };
        let Ok(data) = resp.json::<Value>().await else {
            return Vec::new();
        };
        let answer = data
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        if answer.contains("NONE") {
            return Vec::new();
        }
        static NUM_RE: OnceLock<Regex> = OnceLock::new();
        let re = NUM_RE.get_or_init(|| Regex::new(r"\b(\d+)\b").expect("regex"));
        let mut selected = Vec::new();
        let mut seen = HashSet::new();
        for caps in re.captures_iter(&answer) {
            if let Ok(num) = caps[1].parse::<usize>()
                && num >= 1
                && num <= n
                && seen.insert(num)
            {
                selected.push(entries[num - 1].0.clone());
            }
        }
        selected
    }

    async fn filter_profile_images(
        &self,
        canonical: &str,
        images: Vec<Value>,
        query: &str,
    ) -> Vec<Value> {
        let clean_query = query.trim();
        if clean_query.is_empty() || images.is_empty() {
            return images;
        }
        let token_groups = expand_bilingual_query_groups(clean_query);

        let slug = profile_slug(canonical);
        let visual_index_path = self.cfg.profile_dir.join(&slug).join("visual_index.json");
        let visual_index: Map<String, Value> = fs::read_to_string(&visual_index_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        if !token_groups.is_empty() {
            let mut text_matches = Vec::new();
            for item in &images {
                let url_name = item
                    .get("url")
                    .or_else(|| item.get("filename"))
                    .and_then(Value::as_str)
                    .and_then(|s| Path::new(s).file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                let mut hay = String::new();
                for k in [
                    "description",
                    "photograph_by",
                    "location",
                    "date",
                    "time",
                    "filename",
                ] {
                    if let Some(s) = item.get(k).and_then(Value::as_str) {
                        hay.push_str(s);
                        hay.push(' ');
                    }
                }
                if let Some(v) = visual_index.get(url_name).and_then(Value::as_str) {
                    hay.push_str(v);
                }
                let hay_lower = hay.to_ascii_lowercase();
                if token_groups
                    .iter()
                    .all(|group| group.iter().any(|syn| hay_lower.contains(syn.as_str())))
                {
                    text_matches.push(item.clone());
                }
            }
            if !text_matches.is_empty() {
                return text_matches;
            }
        }

        let mut candidates = Vec::new();
        for item in images {
            let url_name = item
                .get("url")
                .or_else(|| item.get("filename"))
                .and_then(Value::as_str)
                .and_then(|s| Path::new(s).file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            for cand in [
                self.cfg
                    .profile_dir
                    .join(&slug)
                    .join("images")
                    .join(&url_name),
                self.cfg.profile_web_dir.join(&slug).join(&url_name),
            ] {
                if cand.is_file() {
                    candidates.push((item, cand));
                    break;
                }
            }
        }
        self.match_images_via_ollama(&candidates, clean_query).await
    }

    // ─── ALL 24 MCP TOOLS ───────────────────────────────────────────────────

    pub fn tool_detect_faces(&self, image_path: &str) -> Value {
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        let detections = match self.engine.extract_features_from_path(&resolved) {
            Ok(d) => d,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
        let faces: Vec<Value> = detections
            .iter()
            .enumerate()
            .map(|(idx, d)| {
                json!({
                    "face_index": idx,
                    "box_xywh": d.box_xywh,
                    "confidence": (f64::from(d.confidence) * 10000.0).round() / 10000.0,
                    "embeddable": !d.embedding.is_empty(),
                })
            })
            .collect();
        let primary_box = detections.first().map(|d| json!(d.box_xywh));
        let dims = image::image_dimensions(&resolved)
            .ok()
            .map(|(w, h)| json!({ "width": w, "height": h }));
        let mut sess = Map::new();
        sess.insert(
            "source_image_path".to_string(),
            Value::String(resolved.to_string_lossy().to_string()),
        );
        sess.insert(
            "file".to_string(),
            Value::String(
                resolved
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string(),
            ),
        );
        if let Some(b) = primary_box {
            sess.insert("face_box_xywh".to_string(), b);
        }
        if let Some(d) = dims {
            sess.insert("image_dimensions".to_string(), d);
        }
        let canvas_id = save_canvas_session(&self.cfg, "enroll", sess).ok();
        let canvas_link = canvas_id
            .as_ref()
            .map(|id| self.canvas_href("enroll", id));
        let canvas_md = canvas_link
            .as_ref()
            .map(|l| format!("[Open in Enrollment Canvas]({l})"));
        json!({
            "file": resolved.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "faces_detected": faces.len(),
            "faces": faces,
            "canvas_link": canvas_link,
            "canvas_markdown_link": canvas_md,
        })
    }

    pub async fn tool_ocr_document(
        &self,
        image_path: &str,
        max_chunks: i64,
        track_override: &str,
    ) -> Value {
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };

        // Stage 1 (Layout Analysis) + Stage 2 (Script & Modality Track Router: Track A / B / C)
        let p_layout = resolved.clone();
        let override_owned = track_override.to_string();
        let layout_routing = crate::biometrics::run_heavy_blocking(move || {
            analyze_layout_and_route(&p_layout, &override_owned)
        })
        .await
        .ok()
        .and_then(|r| r.ok());

        // Stage 4 (Kraken CRNN / PaddleOCR / Tesseract) + Stage 5 (< 0.75 VLM Fallback)
        // + Stage 6 (Unicode Normalization, Dropped-Dot Titik Repair & Hijri Colophon Extraction)
        let stage34 = if let Some(ref lr) = layout_routing {
            Some(
                run_specialized_recognition_and_postcorrect(
                    &self.cfg,
                    &resolved,
                    lr.track,
                    &lr.segmented_lines,
                )
                .await,
            )
        } else {
            None
        };

        match build_ocr_document_chunks(&self.cfg, &resolved, max_chunks) {
            Ok(mut v) => {
                let mut sess = Map::new();
                sess.insert(
                    "source_image_path".to_string(),
                    Value::String(resolved.to_string_lossy().to_string()),
                );
                sess.insert("file".to_string(), v["file"].clone());
                sess.insert(
                    "image_dimensions".to_string(),
                    v["image_dimensions"].clone(),
                );
                sess.insert("has_rubrication".to_string(), v["has_rubrication"].clone());
                sess.insert("chunks".to_string(), v["chunks"].clone());
                if let Some(ref lr) = layout_routing {
                    sess.insert("layout_analysis".to_string(), lr.layout_json.clone());
                    sess.insert("script_modality_routing".to_string(), lr.routing_json.clone());
                }
                if let Some(ref s34) = stage34 {
                    if let Some(alto) = s34.get("alto_xml").filter(|v| !v.is_null()) {
                        sess.insert("alto_xml".to_string(), alto.clone());
                    }
                    if let Some(coords) = s34.get("alto_line_coordinates").filter(|v| !v.is_null()) {
                        sess.insert("alto_line_coordinates".to_string(), coords.clone());
                    }
                    if let Some(low_c) = s34.get("low_confidence_lines").filter(|v| !v.is_null()) {
                        sess.insert("low_confidence_lines".to_string(), low_c.clone());
                    }
                }
                if let Some(obj) = v.as_object_mut() {
                    if let Some(lr) = layout_routing {
                        obj.insert("layout_analysis".to_string(), lr.layout_json);
                        obj.insert("script_modality_routing".to_string(), lr.routing_json);
                    }
                    if let Some(s34) = stage34 {
                        if let Some(raw_txt) = s34
                            .get("raw_ocr_text")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            obj.insert(
                                "extracted_text".to_string(),
                                Value::String(raw_txt.to_string()),
                            );
                            obj.insert("raw_text".to_string(), Value::String(raw_txt.to_string()));
                        }
                        obj.insert("specialized_ocr_stage".to_string(), s34);
                    }
                }
                if let Ok(cid) = save_canvas_session(&self.cfg, "ocr", sess)
                    && let Some(obj) = v.as_object_mut()
                {
                    let link = self.canvas_href("ocr", &cid);
                    obj.insert("canvas_link".to_string(), Value::String(link.clone()));
                    obj.insert(
                        "canvas_markdown_link".to_string(),
                        Value::String(format!("[Open in Jawi OCR Workbench]({link})")),
                    );
                }
                v
            }
            Err(reason) => json!({ "status": "error", "reason": reason }),
        }
    }

    pub fn tool_decode_jawi(&self, text: &str) -> Value {
        let stage4 = post_correct_jawi_ocr(text);
        let decode_input = stage4["normalized_jawi"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(text);
        let mut res = decode_jawi_text(decode_input.to_string())
            .unwrap_or_else(|e| json!({ "status": "error", "reason": e }));
        if res.get("status").and_then(Value::as_str) != Some("error") {
            if let Some(obj) = res.as_object_mut() {
                obj.insert("stage4_post_correction".to_string(), stage4);
                // Stage 5/6: Filter any leaking Indonesian terms & confirm official DBP spelling
                if let Some(raw_rumi) = obj
                    .get("standard_malay_rumi_text")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                {
                    let (cleaned_rumi, auto_fixes, ambig_flags) =
                        crate::translate::apply_dbp_lexical_gate(&raw_rumi);
                    let status = if !auto_fixes.is_empty() {
                        "repaired_indonesian_leakage"
                    } else if !ambig_flags.is_empty() {
                        "flagged_for_dbp_review"
                    } else {
                        "verified_dbp_ms_my"
                    };
                    obj.insert(
                        "standard_malay_rumi_text".to_string(),
                        Value::String(cleaned_rumi),
                    );
                    obj.insert(
                        "dbp_spelling_verification".to_string(),
                        json!({
                            "status": status,
                            "indonesian_terms_filtered": auto_fixes,
                            "ambiguous_flags": ambig_flags,
                            "official_dbp_spelling_confirmed": ambig_flags.is_empty(),
                        }),
                    );
                }

                // Build clean deterministic Markdown table using DBP-corrected pure Jawi (no Arabic harakat!)
                let j_lines: Vec<String> = obj
                    .get("corrected_jawi_lines")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .filter(|v: &Vec<String>| !v.is_empty())
                    .unwrap_or_else(|| {
                        text.lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(str::to_string)
                            .collect()
                    });
                let r_lines: Vec<String> = obj
                    .get("standard_malay_rumi_lines")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if !j_lines.is_empty() && !r_lines.is_empty() {
                    let mut md = String::from("| Teks Jawi | Rumi |\n| :--- | :--- |\n");
                    for (idx, jl) in j_lines.iter().enumerate() {
                        let rl = r_lines.get(idx).map(String::as_str).unwrap_or("");
                        let cap = if let Some(first) = rl.chars().next() {
                            format!("{}{}", first.to_uppercase(), &rl[first.len_utf8()..])
                        } else {
                            String::new()
                        };
                        md.push_str(&format!("| {} | {} |\n", jl.replace('|', " "), cap.replace('|', " ")));
                    }
                    obj.insert("formatted_markdown_table".to_string(), Value::String(md));
                    obj.insert(
                        "display_instruction".to_string(),
                        Value::String(
                            "STRICT: Output `formatted_markdown_table` VERBATIM followed by `canvas_markdown_link` ONLY. NEVER invent phonetic guesses (e.g. qiyeqqn/kiakn), NEVER add Arabic harakat/baris marks, and NEVER write extra prose commentary.".to_string(),
                        ),
                    );
                }
            }
            let mut sess = Map::new();
            sess.insert(
                "raw_jawi_text".to_string(),
                Value::String(crate::jawi::strip_arabic_harakat(text)),
            );
            if let Ok(cid) = save_canvas_session(&self.cfg, "ocr", sess)
                && let Some(obj) = res.as_object_mut()
            {
                let link = self.canvas_href("ocr", &cid);
                obj.insert("canvas_link".to_string(), Value::String(link.clone()));
                obj.insert(
                    "canvas_markdown_link".to_string(),
                    Value::String(format!("[Open in Jawi OCR Workbench]({link})")),
                );
            }
        }
        res
    }

    /// Dedicated zero-temperature local Vision-AI forensic auditor.
    /// Uses factual observation-first booleans (scene description, physical plausibility,
    /// garbled AI text, visible watermarks, screenshot cues) so Rust computes the verdict deterministically.
    async fn visual_forensic_audit(&self, image_path: &Path) -> Option<Value> {
        let p = image_path.to_path_buf();
        let b64 = tokio::task::spawn_blocking(move || encode_image_b64(&p, 384))
            .await
            .ok()?
            .ok()?;

        let prompt = concat!(
            "Inspect this image carefully and reply ONLY with JSON (no markdown):\n",
            "{\n",
            "  \"scene_description\": \"one short sentence describing what is in the image\",\n",
            "  \"physically_possible_in_real_life\": true or false,\n",
            "  \"has_garbled_ai_text\": true or false,\n",
            "  \"visible_watermark\": \"none\",\n",
            "  \"is_screenshot_or_repost\": true or false,\n",
            "  \"anomalies\": [],\n",
            "  \"reason\": \"one short sentence\"\n",
            "}\n",
            "Rules:\n",
            "- physically_possible_in_real_life is FALSE if the image shows something impossible in reality (such as a living human head fused onto a metal robot/cyborg/animal body, sci-fi hybrid, floating impossible objects, or surreal CGI). It is TRUE for ordinary real people, events, buildings, or documents (even if background is blurry or lighting is bright).\n",
            "- has_garbled_ai_text is TRUE only if visible letters/numbers on chests, signs, or labels are distorted/nonsense AI gibberish.\n",
            "- visible_watermark: put \"none\" if no watermark/logo is visible, otherwise put the exact name (e.g. \"Gemini\", \"Veo\", \"Sora\", \"TikTok\", \"Shutterstock\", \"Getty\")."
        );

        let body = json!({
            "model": self.cfg.vision_model,
            "stream": false,
            "think": false,
            "keep_alive": "30m",
            "options": { "temperature": 0, "num_predict": 160, "num_ctx": OLLAMA_UNIFORM_NUM_CTX },
            "messages": [{
                "role": "user",
                "content": prompt,
                "images": [b64],
            }],
        });

        let resp = self
            .http
            .post(&self.cfg.ollama_url)
            .timeout(std::time::Duration::from_secs(90))
            .json(&body)
            .send()
            .await
            .ok()?;
        let data = resp.json::<Value>().await.ok()?;
        let raw = data
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if raw.is_empty() {
            return None;
        }
        let parsed: Value = serde_json::from_str(raw).ok().or_else(|| {
            let start = raw.find('{')?;
            let end = raw.rfind('}')?;
            (end > start).then(|| serde_json::from_str(&raw[start..=end]).ok())?
        })?;
        if !parsed.is_object() {
            return None;
        }
        Some(parsed)
    }

    /// Multi-layer deep authenticity check:
    /// Layer 1: Archive SHA-256 & perceptual hash duplicate check
    /// Layer 2: Deep metadata, C2PA/JUMBF, IPTC DigitalSourceType, XMP, PNG chunks, JPEG structure
    /// Layer 3: Pixel-level ELA splice check, local noise CV, 8x8 blockiness, lossless LSB probe
    /// Layer 4: Dedicated zero-temperature local Vision-AI forensic audit fused into the verdict
    /// Layers 1–3 (CPU/disk) run concurrently with Layer 4 (Ollama HTTP) via `tokio::join!`.
    /// Fast deterministic 3-layer forensics (SHA-256 + cached perceptual duplicate check +
    /// EXIF/C2PA/watermark + JPEG/ELA/LSB pixel forensics) with ZERO nested Ollama LLM calls.
    /// Used by conservation, document summary, and general image analysis for ~5-10x faster latency.
    pub async fn analyze_authenticity_fast(&self, path: &Path) -> Result<Value, String> {
        let p = path.to_path_buf();
        let profile_dir = self.cfg.profile_dir.clone();
        let locations_dir = self.cfg.locations_dir.clone();
        let documents_dir = self.cfg.documents_dir.clone();
        tokio::task::spawn_blocking(move || {
            let roots = [
                profile_dir.as_path(),
                locations_dir.as_path(),
                documents_dir.as_path(),
            ];
            analyze_authenticity(&p, &roots)
        })
        .await
        .map_err(|e| format!("Forensics task failed: {e}"))?
    }

    pub async fn analyze_authenticity_deep(&self, path: &Path) -> Result<Value, String> {
        let p = path.to_path_buf();
        let profile_dir = self.cfg.profile_dir.clone();
        let locations_dir = self.cfg.locations_dir.clone();
        let documents_dir = self.cfg.documents_dir.clone();
        let file_forensics_fut = tokio::task::spawn_blocking(move || {
            let roots = [
                profile_dir.as_path(),
                locations_dir.as_path(),
                documents_dir.as_path(),
            ];
            analyze_authenticity(&p, &roots)
        });
        let visual_fut = async {
            if is_image_ext(path) {
                self.visual_forensic_audit(path).await
            } else {
                None
            }
        };
        let (file_res, visual_opt) = tokio::join!(file_forensics_fut, visual_fut);
        let mut report = file_res.map_err(|e| format!("Forensics task failed: {e}"))??;
        if let Some(visual) = visual_opt {
            fuse_visual_audit(&mut report, visual);
        }
        Ok(report)
    }

    pub fn public_ui_url(&self) -> String {
        std::env::var("ARKIB_PUBLIC_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("http://localhost:{}", self.cfg.port))
    }

    fn canvas_href(&self, mode: &str, id: &str) -> String {
        format!("{}/ui#arkib-canvas:{mode}:{id}", self.public_ui_url())
    }

    /// Ultra-fast (~1ms) intent-clarification tool for image-only uploads (no text prompt).
    /// Avoids burning heavy Vision/ONNX/Ollama tokens before the user selects an action.
    /// Pipeline 1: 100% Deterministic File/Image Action Router (0 LLM calls).
    /// Uses file extension + size + SHA-256 + domain classifier only; logs every routing decision
    /// to `audit_log.jsonl`. Never auto-picks when confidence < 0.60, and hides Face/Enhance for docs.
    pub fn tool_choose_image_action(&self, image_path: &str) -> Value {
        let resolved = self.resolve_image_path(image_path).ok();
        let audit_path = self.cfg.project_root.join("data").join("logs").join("audit_log.jsonl");
        route_uploaded_file_deterministically(resolved.as_deref(), Some(&audit_path))
    }

    pub async fn tool_analyze_image(&self, image_path: &str) -> Value {
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };

        // Overlap heavy CPU/ONNX work (CLIP location match, YuNet faces, conservation) with deep authenticity + Ollama.
        let rp = resolved.clone();
        let engine = self.engine.clone();
        let loc_store = self.location_store.clone();
        let cfg = self.cfg.clone();
        let vision_task = tokio::task::spawn_blocking(move || {
            let mut matched_locations = Vec::new();
            if let Ok(emb) = engine.embed_full_image_from_path(&rp) {
                let hits = loc_store.search(&emb, 3);
                for hit in hits {
                    if hit.score >= 0.78 {
                        let loc_detail = load_location(&cfg, &hit.point.crop_path);
                        matched_locations.push(json!({
                            "location_name": hit.point.identity,
                            "location_slug": hit.point.crop_path,
                            "similarity": (f64::from(hit.score) * 10000.0).round() / 10000.0,
                            "matched_reference_image": hit.point.filename,
                            "location_details": loc_detail,
                        }));
                    }
                }
            }
            let faces_detected = engine
                .extract_features_from_path(&rp)
                .map(|d| d.len())
                .unwrap_or(0);
            let conservation = analyze_image_quality_and_conservation(&rp)
                .unwrap_or_else(|e| json!({ "error": e }));
            (matched_locations, faces_detected, conservation)
        });

        let (auth_res, vision_res) =
            tokio::join!(self.analyze_authenticity_fast(&resolved), vision_task);
        let authenticity = auth_res.unwrap_or_else(|e| json!({ "error": e }));
        let metadata = authenticity
            .get("metadata")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| {
                extract_file_metadata(&resolved).unwrap_or_else(|e| json!({ "error": e }))
            });
        let auth_compact = json!({
            "verdict": authenticity["verdict"],
            "plain_language_verdict": authenticity["plain_language_verdict"],
            "fraud_risk": authenticity["fraud_risk"],
            "confidence": authenticity["confidence"],
            "is_exact_copy": authenticity["is_exact_copy"],
            "is_near_duplicate_copy": authenticity["is_near_duplicate_copy"],
            "c2pa_present": authenticity["c2pa_present"],
            "camera_exif_present": authenticity["camera_exif_present"],
        });
        let (matched_locations, faces_detected, conservation) =
            vision_res.unwrap_or_else(|e| (Vec::new(), 0, json!({ "error": e.to_string() })));

        json!({
            "file": resolved.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "file_metadata": metadata,
            "authenticity_analysis": auth_compact,
            "conservation_assessment": conservation,
            "matched_archival_locations": matched_locations,
            "faces_detected": faces_detected,
            "analysis_instruction": "Present the extracted metadata, the fused authenticity verdict (Original/Copy/AI-Generated/Manipulated — NEVER override a HIGH or MEDIUM risk verdict), image quality & archival damage assessment (tear/faded/mold/aging + healing suggestions), and any matched archival location details in clear, friendly language.",
        })
    }

    /// Describes a natural-scene or non-document image directly in Standard Bahasa Melayu Malaysia (`ms-MY`)
    /// using the local Ollama Vision model (`cfg.vision_model`), post-filtered through the DBP lexical gate,
    /// with a deterministic YOLOv8n + image-metadata fallback if the VLM is unavailable.
    pub async fn tool_describe_scene(&self, image_path: &str, prompt: &str) -> Value {
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "error": reason }),
        };

        let rp_yolo = resolved.clone();
        let cfg_yolo = self.cfg.clone();
        let (img_b64_opt, detected_objs, dims) = tokio::task::spawn_blocking(move || {
            use base64::Engine as _;
            let b64 = fs::read(&rp_yolo)
                .ok()
                .map(|b| base64::engine::general_purpose::STANDARD.encode(b));
            let (objs, dims) = match image::open(&rp_yolo) {
                Ok(img) => {
                    let d = (img.width(), img.height());
                    let found = crate::ocr_pipeline::detect_objects_yolov8n(&cfg_yolo, &img)
                        .unwrap_or_default();
                    let mut counts: std::collections::BTreeMap<String, usize> =
                        std::collections::BTreeMap::new();
                    for o in found {
                        if o.confidence >= 0.35 {
                            *counts.entry(o.label).or_insert(0) += 1;
                        }
                    }
                    let labels: Vec<String> = counts
                        .into_iter()
                        .map(|(k, c)| if c > 1 { format!("{k} (×{c})") } else { k })
                        .collect();
                    (labels, d)
                }
                Err(_) => (Vec::new(), (0, 0)),
            };
            (b64, objs, dims)
        })
        .await
        .unwrap_or((None, Vec::new(), (0, 0)));

        let user_prompt = if prompt.trim().is_empty() {
            "Huraikan subjek utama, haiwan, manusia, objek, aksi, dan suasana latar belakang dalam gambar ini secara jelas, tepat, dan semula jadi dalam Bahasa Melayu standard Malaysia (ms-MY).".to_string()
        } else {
            prompt.trim().to_string()
        };

        let sys_prompt = "Anda ialah penganalisis visual ArkibVision (Arkib Negara Malaysia). \
            Huraikan apa yang kelihatan dalam imej secara tepat, ringkas (2-4 ayat), dan jelas dalam Bahasa Melayu standard Malaysia (ms-MY, DBP). \
            JANGAN gunakan perkataan Indonesia. JANGAN reka teks yang tiada dalam gambar.";

        let mut vlm_desc: Option<String> = None;
        if let Some(b64) = img_b64_opt {
            let _inference_permit = crate::orchestrator::acquire_inference_permit().await;
            let _guard = crate::memory::acquire_ollama_guard().await;
            let body = json!({
                "model": self.cfg.vision_model,
                "stream": false,
                "think": false,
                "keep_alive": "30m",
                "options": {
                    "temperature": 0.2,
                    "num_predict": 320,
                    "num_ctx": OLLAMA_UNIFORM_NUM_CTX
                },
                "messages": [
                    { "role": "system", "content": sys_prompt },
                    { "role": "user", "content": user_prompt, "images": [b64] }
                ]
            });
            if let Ok(resp) = self
                .http
                .post(&self.cfg.ollama_url)
                .timeout(std::time::Duration::from_secs(90))
                .json(&body)
                .send()
                .await
                && resp.status().is_success()
                && let Ok(val) = resp.json::<Value>().await
            {
                let raw = val
                    .pointer("/message/content")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(txt) = raw {
                    let (dbp_clean, _, _) = crate::translate::apply_dbp_lexical_gate(txt);
                    vlm_desc = Some(dbp_clean);
                }
            }
        }

        let final_desc = if let Some(desc) = vlm_desc {
            desc
        } else if !detected_objs.is_empty() {
            format!(
                "Imej visual ({}×{} piksel) ini memaparkan objek utama yang dikesan: {}.",
                dims.0,
                dims.1,
                detected_objs.join(", ")
            )
        } else {
            format!(
                "Imej visual ({}×{} piksel) telah dimuatkan; tiada teks dokumen atau wajah berdaftar dikesan, dan model penerangan visual tempatan tidak tersedia buat masa ini.",
                dims.0, dims.1
            )
        };

        json!({
            "status": "ok",
            "file": resolved.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "description": final_desc,
            "malay_description": final_desc,
            "objects_detected": detected_objs,
            "dimensions": { "width": dims.0, "height": dims.1 },
            "locale": "ms-MY"
        })
    }

    fn persist_diagnostic_report(&self, kind: &str, report: &Value) -> Option<String> {
        let dir = self
            .cfg
            .project_root
            .join("data")
            .join("processed")
            .join("reports");
        fs::create_dir_all(&dir).ok()?;
        let fname = format!("{kind}_{}.json", &Uuid::new_v4().simple().to_string()[..10]);
        let path = dir.join(&fname);
        let bytes = serde_json::to_vec_pretty(report).ok()?;
        fs::write(&path, bytes).ok()?;
        Some(format!("data/processed/reports/{fname}"))
    }

    pub async fn tool_assess_conservation(&self, image_path: &str) -> Value {
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        let rp = resolved.clone();
        let cons_fut =
            tokio::task::spawn_blocking(move || analyze_image_quality_and_conservation(&rp));
        let (cons_res, auth_res) =
            tokio::join!(cons_fut, self.analyze_authenticity_fast(&resolved));
        let mut report = match cons_res {
            Ok(Ok(r)) => r,
            Ok(Err(reason)) => return json!({ "status": "error", "reason": reason }),
            Err(e) => return json!({ "status": "error", "reason": e.to_string() }),
        };
        if let Ok(auth) = auth_res
            && let Some(obj) = report.as_object_mut()
        {
            obj.insert(
                "authenticity_summary".to_string(),
                json!({
                    "verdict": auth["verdict"],
                    "plain_language_verdict": auth["plain_language_verdict"],
                    "fraud_risk": auth["fraud_risk"],
                    "confidence": auth["confidence"],
                    "is_exact_copy": auth["is_exact_copy"],
                    "is_near_duplicate_copy": auth["is_near_duplicate_copy"],
                    "c2pa_present": auth["c2pa_present"],
                    "camera_exif_present": auth["camera_exif_present"],
                }),
            );
        }
        if let Some(ref_path) = self.persist_diagnostic_report("conservation", &report)
            && let Some(obj) = report.as_object_mut()
        {
            obj.insert("saved_report_ref".to_string(), Value::String(ref_path));
        }
        report
    }

    /// Focused VLM transcription on an isolated (and inverted dark-on-light) signboard ROI crop,
    /// followed by Unicode normalization + Bilingual Jawi↔Rumi cross-validation.
    async fn extract_signboard_roi_text(
        &self,
        roi_path: &Path,
    ) -> Option<(String, String, Value)> {
        let p = roi_path.to_path_buf();
        let b64 = tokio::task::spawn_blocking(move || encode_image_b64(&p, 1024))
            .await
            .ok()?
            .ok()?;
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(45))
            .build()
            .ok()?;
        let prompt = "Read ONLY the text printed on this cropped Malaysian signboard. Return strict JSON with exactly two string keys: {\"jawi_text\": \"...\", \"rumi_text\": \"...\"}. Put all Jawi/Arabic script lines in jawi_text (empty string if none) and all Latin/Rumi/postcode lines in rumi_text. Output JSON only.";
        let payload = json!({
            "model": &self.cfg.vision_model,
            "stream": false,
            "format": "json",
            "options": { "temperature": 0.0, "num_predict": 256, "num_ctx": 4096 },
            "messages": [
                { "role": "user", "content": prompt, "images": [b64] }
            ]
        });
        let resp = client
            .post(&self.cfg.ollama_url)
            .json(&payload)
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        let content = body
            .pointer("/message/content")
            .or_else(|| body.pointer("/choices/0/message/content"))
            .and_then(Value::as_str)?;
        let parsed: Value = serde_json::from_str(content.trim()).ok()?;
        let raw_jawi = parsed
            .get("jawi_text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let rumi = parsed
            .get("rumi_text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if raw_jawi.is_empty() && rumi.is_empty() {
            return None;
        }
        let post = post_correct_jawi_ocr(&raw_jawi);
        let norm_jawi = post["normalized_jawi"]
            .as_str()
            .unwrap_or(&raw_jawi)
            .to_string();
        let bilingual = if !norm_jawi.is_empty() && !rumi.is_empty() {
            cross_validate_bilingual_signboard(&norm_jawi, &rumi)
        } else {
            json!({
                "verified_jawi": norm_jawi,
                "reference_rumi": rumi,
                "bilingual_repairs_count": 0,
                "bilingual_repairs": []
            })
        };
        let verified_jawi = bilingual["verified_jawi"]
            .as_str()
            .unwrap_or(&norm_jawi)
            .to_string();
        Some((verified_jawi, rumi, bilingual))
    }

    pub async fn tool_enhance_image(&self, image_path: &str, mode: &str) -> Value {
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        let cfg_cl = self.cfg.clone();
        let res_path = resolved.clone();
        let mode_owned = mode.to_string();
        let is_face_restore = matches!(
            mode.trim().to_ascii_lowercase().as_str(),
            "face_restore" | "portrait_restore" | "codeformer" | "face_enhance"
        );
        // Run YuNet multi-face detection first for face_restore (strict face-only gate!)
        let face_boxes: Vec<[i32; 4]> = if is_face_restore {
            let fe = self.engine.clone();
            let p_det = resolved.clone();
            crate::biometrics::run_heavy_blocking(move || {
                fe.extract_features_from_path(&p_det)
                    .map(|dets| dets.into_iter().map(|d| d.box_xywh).collect())
                    .unwrap_or_default()
            })
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let enh_result = crate::biometrics::run_heavy_blocking(move || {
            enhance_archival_image_with_faces(&cfg_cl, &res_path, &mode_owned, &face_boxes)
        })
        .await
        .unwrap_or_else(|e| Err(format!("Enhancement task error: {e}")));

        match enh_result {
            Ok(mut res) => {
                let is_scene_preserved = res
                    .get("scene_text_preserved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let signboard_roi_url = res
                    .get("signboard_roi_image_url")
                    .and_then(Value::as_str)
                    .map(String::from);

                // For Scene-Text signage, extract Jawi + Rumi directly from the isolated inverted OCR crop
                let mut extracted_jawi: Option<String> = None;
                let mut extracted_rumi: Option<String> = None;
                let mut bilingual_check: Option<Value> = None;
                if is_scene_preserved
                    && let Some(crop_fname) = res
                        .get("ocr_ready_filename")
                        .or_else(|| res.get("signboard_roi_filename"))
                        .and_then(Value::as_str)
                {
                    let crop_path = self
                        .cfg
                        .project_root
                        .join("data")
                        .join("processed")
                        .join("enhanced")
                        .join(crop_fname);
                    if crop_path.is_file()
                        && let Some((j, r, bi)) = self.extract_signboard_roi_text(&crop_path).await
                    {
                        if let Some(obj) = res.as_object_mut() {
                            obj.insert("signboard_extracted_jawi".into(), Value::String(j.clone()));
                            obj.insert("signboard_extracted_rumi".into(), Value::String(r.clone()));
                            obj.insert("signboard_bilingual_check".into(), bi.clone());
                        }
                        extracted_jawi = Some(j);
                        extracted_rumi = Some(r);
                        bilingual_check = Some(bi);
                    }
                }

                if let Some(out_name) = res
                    .get("enhanced_filename")
                    .and_then(Value::as_str)
                    .map(String::from)
                {
                    let enh_path = self
                        .cfg
                        .project_root
                        .join("data")
                        .join("processed")
                        .join("enhanced")
                        .join(&out_name);
                    if let (Ok(b_bytes), Ok(a_bytes)) = (fs::read(&resolved), fs::read(&enh_path)) {
                        let b_name = resolved
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("original.jpg");
                        let scale_f = res.get("scale_factor").and_then(Value::as_u64).unwrap_or(1);
                        let title = if is_scene_preserved {
                            "Scene-Text Signage Preservation & ROI Extraction".to_string()
                        } else {
                            match (mode.trim().to_ascii_lowercase().as_str(), scale_f) {
                                (_, 4) => "AI Super-Resolution (4×) Comparison".to_string(),
                                (_, 2) => "AI Super-Resolution (2×) Comparison".to_string(),
                                ("deyellow_restore", _) => "De-Yellow & Color Restoration".to_string(),
                                ("jawi_ink_contrast", _) => "Jawi Ink Contrast Boost".to_string(),
                                ("denoise_sharpen", _) => "Denoise & Sharpen Restoration".to_string(),
                                _ => "Archival Image Enhancement Comparison".to_string(),
                            }
                        };
                        if let Ok((sid, _)) = crate::compare::build_file_comparison_session(
                            &self.cfg, &title, b_name, &b_bytes, &out_name, &a_bytes,
                        ) {
                            // Persist signboard ROI URL + extracted Jawi/Rumi inside compare session JSON
                            if signboard_roi_url.is_some() || extracted_jawi.is_some() {
                                let sess_path = crate::canvas::canvas_sessions_dir(&self.cfg)
                                    .join(format!("compare_{sid}.json"));
                                if let Ok(raw) = fs::read_to_string(&sess_path)
                                    && let Ok(mut sv) = serde_json::from_str::<Value>(&raw)
                                    && let Some(so) = sv.as_object_mut()
                                {
                                    so.insert("scene_text_preserved".into(), Value::Bool(is_scene_preserved));
                                    if let Some(ref u) = signboard_roi_url {
                                        so.insert("signboard_roi_image_url".into(), Value::String(u.clone()));
                                    }
                                    if let Some(ref j) = extracted_jawi {
                                        so.insert("signboard_extracted_jawi".into(), Value::String(j.clone()));
                                    }
                                    if let Some(ref r) = extracted_rumi {
                                        so.insert("signboard_extracted_rumi".into(), Value::String(r.clone()));
                                    }
                                    if let Some(ref bi) = bilingual_check {
                                        so.insert("signboard_bilingual_check".into(), bi.clone());
                                    }
                                    if let Ok(bytes) = serde_json::to_vec_pretty(&sv) {
                                        let _ = fs::write(&sess_path, bytes);
                                    }
                                }
                            }
                            if let Some(obj) = res.as_object_mut() {
                                let href = self.canvas_href("compare", &sid);
                                let link = format!(
                                    "[Open Before/After Comparison Studio]({href})"
                                );
                                obj.insert("canvas_compare_session_id".into(), Value::String(sid));
                                obj.insert("canvas_compare_link".into(), Value::String(link.clone()));
                                let instr = if is_scene_preserved {
                                    format!(
                                        "Scene Photo Detected: Display ![Before · Original](original_image_url) and ![After · Enhanced](enhanced_image_url). Do NOT output a redundant Before/After table when metrics are identical. Include the cropped signboard ROI using ![Cropped Signboard ROI](signboard_roi_image_url) alongside signboard_extracted_jawi and signboard_extracted_rumi, and include this clickable card on its own line: {link}"
                                    )
                                } else {
                                    format!(
                                        "Display BOTH Before and After images using ![Before · Original](original_image_url) and ![After · Enhanced](enhanced_image_url), present the Before vs After metrics in a clean Markdown table (| Metric | Before | After |) with readable labels (no raw constants), and include this clickable card on its own line: {link}"
                                    )
                                };
                                obj.insert("display_instruction".into(), Value::String(instr));
                            }
                        }
                    }
                }
                res
            }
            Err(reason) => json!({ "status": "error", "reason": reason }),
        }
    }

    pub fn tool_compare_before_after(
        &self,
        document_slug_or_query: &str,
        before_path: &str,
        after_path: &str,
        title: &str,
    ) -> Value {
        let q_doc = document_slug_or_query.trim();
        let bp = before_path.trim();
        let ap = after_path.trim();

        // Case 1: Compare two explicit image/document files
        if !bp.is_empty() && !ap.is_empty() {
            let resolve_any = |raw: &str| -> Result<PathBuf, String> {
                let direct = PathBuf::from(raw);
                if direct.is_file() {
                    return Ok(direct);
                }
                self.resolve_image_path(raw)
            };
            let b_resolved = match resolve_any(bp) {
                Ok(p) => p,
                Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
            };
            let a_resolved = match resolve_any(ap) {
                Ok(p) => p,
                Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
            };
            let (Ok(b_bytes), Ok(a_bytes)) = (fs::read(&b_resolved), fs::read(&a_resolved)) else {
                return json!({ "status": "error", "reason": "Could not read before or after file bytes." });
            };
            let b_name = b_resolved
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("before.bin");
            let a_name = a_resolved
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("after.bin");
            let cmp_title = if title.trim().is_empty() {
                format!("{b_name} → {a_name}")
            } else {
                title.trim().to_string()
            };
            return match crate::compare::build_file_comparison_session(
                &self.cfg, &cmp_title, b_name, &b_bytes, a_name, &a_bytes,
            ) {
                Ok((sid, cmp)) => {
                    let href = self.canvas_href("compare", &sid);
                    let link = format!(
                        "[Open Before/After Comparison Studio]({href})"
                    );
                    json!({
                        "status": "ok",
                        "comparison_kind": cmp["comparison_kind"],
                        "title": cmp_title,
                        "changed_page_count": cmp["document_pages"]["changed_page_count"],
                        "total_pages": cmp["document_pages"]["total_pages"],
                        "migration_verdict": cmp["migration_fidelity"]["verdict"],
                        "canvas_compare_session_id": sid,
                        "canvas_compare_link": link,
                        "display_instruction": format!("Summarize the key Before → After metrics and include this clickable card on its own line: {link}"),
                    })
                }
                Err(reason) => json!({ "status": "error", "reason": reason }),
            };
        }

        // Case 2: Compare an archived document Original vs Latest
        if !q_doc.is_empty() {
            let docs = list_documents(&self.cfg);
            let q_lc = q_doc.to_ascii_lowercase();
            let matched = docs.iter().find(|d| {
                d["slug"].as_str().unwrap_or("").eq_ignore_ascii_case(&q_lc)
                    || d["title"]
                        .as_str()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&q_lc)
            });
            if let Some(doc) = matched {
                let slug = doc["slug"].as_str().unwrap_or("").to_string();
                let doc_title = doc["title"].as_str().unwrap_or(&slug).to_string();
                if let Ok(cmp) =
                    crate::compare::build_archived_document_comparison(&self.cfg, &slug)
                {
                    let href = self.canvas_href("compare", &format!("doc_{slug}"));
                    let link = format!(
                        "[Open Before/After Comparison Studio]({href})"
                    );
                    return json!({
                        "status": "ok",
                        "comparison_kind": "document",
                        "document_slug": slug,
                        "title": doc_title,
                        "revision_count": cmp["revision_count"],
                        "changed_page_count": cmp["document_pages"]["changed_page_count"],
                        "total_pages": cmp["document_pages"]["total_pages"],
                        "intake_metadata": cmp["intake_metadata"],
                        "canvas_compare_link": link,
                        "display_instruction": format!("Summarize Original vs Latest changes (changed pages & metadata) and include this clickable card on its own line: {link}"),
                    });
                }
            }
        }

        // Case 3: Open interactive Compare Studio so user can pick a document or drop Before/After files
        let href = self.canvas_href("compare", "new");
        let link = format!("[Open Before/After Comparison Studio]({href})");
        json!({
            "status": "ready",
            "message": "Interactive Before & After Comparison Studio is ready.",
            "canvas_compare_link": link,
            "display_instruction": format!("Include this clickable card on its own line so the user can open the interactive Before & After Comparison Studio directly: {link}"),
        })
    }

    pub fn tool_verify_integrity(&self, update_manifest: bool) -> Value {
        let archive_roots = [
            self.cfg.profile_dir.as_path(),
            self.cfg.locations_dir.as_path(),
            self.cfg.documents_dir.as_path(),
        ];
        match verify_archive_integrity(
            &self.cfg.checksum_manifest_file,
            &archive_roots,
            update_manifest,
        ) {
            Ok(report) => report,
            Err(reason) => json!({ "status": "error", "reason": reason }),
        }
    }

    pub async fn tool_system_health(&self) -> Value {
        let identities = self.store.list_counts().len();
        let vectors = self.store.total_vectors();
        let locations = list_locations(&self.cfg).len();
        let documents = list_documents(&self.cfg).len();
        let pending = self
            .load_pending_requests()
            .values()
            .filter(|r| r.get("status").and_then(Value::as_str) == Some("pending"))
            .count();
        self.monitor
            .snapshot(
                &self.cfg,
                &self.http,
                ArchiveCounts {
                    identities,
                    vectors,
                    locations,
                    documents,
                    pending_requests: pending,
                },
            )
            .await
    }

    pub fn clear_temp_image_caches(&self) -> Value {
        let mut removed_files = 0usize;
        let mut freed_bytes = 0u64;
        for subdir in ["ocr-chunks", "enhanced"] {
            let dir = self.cfg.librechat_dir.join("images").join(subdir);
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Ok(m) = fs::metadata(&p) {
                            freed_bytes += m.len();
                        }
                        if fs::remove_file(&p).is_ok() {
                            removed_files += 1;
                        }
                    }
                }
            }
        }
        let (stale_canvas_removed, stale_canvas_bytes) =
            cleanup_stale_canvas_sessions(&self.cfg, 24 * 60 * 60);
        removed_files += stale_canvas_removed;
        freed_bytes += stale_canvas_bytes;
        self.clear_identification_cache();
        json!({
            "status": "cleared",
            "removed_files": removed_files,
            "stale_canvas_sessions_removed": stale_canvas_removed,
            "freed_bytes": freed_bytes,
            "freed_mb": ((freed_bytes as f64) / (1024.0 * 1024.0) * 100.0).round() / 100.0,
        })
    }

    pub async fn tool_detect_authenticity(&self, file_path: &str) -> Value {
        let resolved = match self.resolve_image_path(file_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        match self.analyze_authenticity_deep(&resolved).await {
            Ok(mut report) => {
                if let Some(ref_path) = self.persist_diagnostic_report("authenticity", &report)
                    && let Some(obj) = report.as_object_mut()
                {
                    obj.insert("saved_report_ref".to_string(), Value::String(ref_path));
                    // Trim heavy nested raw metadata maps from the MCP reply; full dump is saved on disk.
                    if let Some(meta) = obj.get_mut("metadata").and_then(Value::as_object_mut) {
                        meta.remove("png_text_chunks");
                        meta.remove("exif_all");
                    }
                }
                report
            }
            Err(reason) => json!({ "status": "error", "reason": reason }),
        }
    }

    /// 4-Step Regionalized `ms-MY` (DBP) Archival Translation Pipeline with Indonesian leakage gate.
    pub async fn tool_translate_dbp(&self, text: &str, target_language: &str) -> Value {
        crate::translate::run_dbp_translation_pipeline(&self.http, &self.cfg, text, target_language)
            .await
    }

    pub async fn tool_summarize_document(
        &self,
        file_path: &str,
        raw_text: &str,
        language: &str,
    ) -> Value {
        let mut text = raw_text.trim().to_string();
        let mut file_meta: Value = Value::Null;
        let mut authenticity: Value = Value::Null;
        let mut ocr_chunks: Value = Value::Null;

        if text.is_empty() && !file_path.trim().is_empty() {
            let resolved = match self.resolve_image_path(file_path) {
                Ok(p) => p,
                Err(_) => {
                    let direct = PathBuf::from(file_path.trim());
                    let rel = self.cfg.project_root.join(file_path.trim());
                    if direct.is_file() {
                        direct
                    } else if rel.is_file() {
                        rel
                    } else {
                        return json!({
                            "status": "unresolved",
                            "reason": format!("Document '{file_path}' not found on disk."),
                        });
                    }
                }
            };
            file_meta = summarize_file_info(&resolved).unwrap_or(Value::Null);
            authenticity = self
                .analyze_authenticity_fast(&resolved)
                .await
                .unwrap_or(Value::Null);
            if is_image_ext(&resolved) {
                ocr_chunks =
                    build_ocr_document_chunks(&self.cfg, &resolved, 3).unwrap_or(Value::Null);
            } else {
                text = extract_text_from_file(&resolved).unwrap_or_default();
            }
        }

        if text.is_empty() && !ocr_chunks.is_null() {
            return json!({
                "status": "image_document_chunked",
                "file_metadata": file_meta,
                "authenticity_analysis": authenticity,
                "ocr_document_chunks": ocr_chunks,
                "instruction": "Read the attached document image chunk-by-chunk, extract all text accurately, then produce a structured archival description & summary covering: Summary, Key Topics, Key Names, Key Dates, Events, and the Authenticity Verdict.",
            });
        }

        if text.is_empty() {
            return json!({
                "status": "rejected",
                "reason": "Provide either `text` or a valid `file_path` (TXT, MD, CSV, JSON, HTML, DOCX, PDF, or image scan).",
            });
        }

        let structure = extract_document_structure(&text);
        let ai_summary = summarize_with_ollama(&self.http, &self.cfg, &text, language).await;
        let final_summary = ai_summary.clone().unwrap_or_else(|| {
            structure["extractive_summary"]
                .as_str()
                .unwrap_or("")
                .to_string()
        });

        json!({
            "status": "summarized",
            "file_metadata": file_meta,
            "authenticity_analysis": authenticity,
            "archival_summary": final_summary,
            "generated_by_llm": ai_summary.is_some(),
            "structured_extraction": structure,
        })
    }

    pub fn tool_search_locations(&self, query: &str) -> Value {
        let items = search_locations(&self.cfg, query);
        json!({
            "status": if items.is_empty() { "not_found" } else { "found" },
            "query": query,
            "total_matches": items.len(),
            "locations": items,
        })
    }

    pub fn tool_search_documents(&self, query: &str, script_filter: &str) -> Value {
        let items = search_documents(&self.cfg, query, script_filter);
        json!({
            "status": if items.is_empty() { "not_found" } else { "found" },
            "query": query,
            "script_filter": script_filter,
            "total_matches": items.len(),
            "documents": items,
        })
    }

    pub fn tool_identify_faces(
        &self,
        image_path: &str,
        threshold: f32,
        save_new_image: bool,
    ) -> Value {
        if let Err(reason) = check_strict_face_model_guard(
            strict_face_model_enabled(),
            self.engine.is_face_model_fallback_active(),
        ) {
            return json!({
                "status": "error",
                "error": reason,
                "reason": reason,
                "database_status": "STRICT_FACE_MODEL_REQUIRED",
                "face_model_fallback_active": true,
            });
        }
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        let safe_threshold = threshold.max(self.engine.default_identify_threshold());

        let build_display_instruction = |status: &str| -> Value {
            if status == "MATCHED" {
                Value::String(
                    "If the user only asked who the person is, reply concisely with the enrolled name(s) and confidence. If the user also asked for details/profile/photos, render Table 1 (| Field | Value | from matched_profiles[0].public_fields) and Table 2 (| Image | Description | Photograph by | Location | Date | Time |) with ONE ROW FOR EVERY IMAGE in matched_profiles[0].images.".to_string(),
                )
            } else {
                Value::Null
            }
        };

        if let Some(cached) = self.cached_identification(&resolved, safe_threshold) {
            let cached_matches = cached["matches"].as_array().cloned().unwrap_or_default();
            let mut unique_names = Vec::new();
            for m in &cached_matches {
                if let Some(id) = m.get("identity").and_then(Value::as_str)
                    && id != "Unknown"
                    && !unique_names.contains(&id.to_string())
                {
                    unique_names.push(id.to_string());
                }
            }
            let matched_profiles: Vec<Value> = unique_names
                .iter()
                .filter_map(|n| self.public_profile_display(n))
                .collect();
            let status = if !unique_names.is_empty() {
                "MATCHED"
            } else if cached_matches.is_empty() {
                "NO_FACE_DETECTED"
            } else {
                "NOT_IN_DATABASE"
            };
            let ocr_chunks = if status == "NO_FACE_DETECTED" {
                build_ocr_document_chunks(&self.cfg, &resolved, 3).ok()
            } else {
                None
            };
            return json!({
                "file": cached["file"],
                "database_status": status,
                "faces_detected": cached_matches.len(),
                "matched_identities": unique_names,
                "matched_profiles": matched_profiles,
                "ocr_document_chunks": ocr_chunks,
                "display_instruction": build_display_instruction(status),
                "applied_threshold": (f64::from(safe_threshold) * 10000.0).round() / 10000.0,
                "matches_count": cached_matches.len(),
                "matches": cached_matches,
                "deduplicated": true,
                "cached_from": cached["cached_from"],
            });
        }

        let clean_matches = match self.recognize_path(&resolved, safe_threshold) {
            Ok(m) => m,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
        let mut matched_names = Vec::new();
        for m in &clean_matches {
            if let Some(id) = m.get("identity").and_then(Value::as_str)
                && id != "Unknown"
            {
                matched_names.push(id.to_string());
            }
        }

        let mut gallery_saved = false;
        if save_new_image && clean_matches.len() == 1 && matched_names.len() == 1 {
            let score = clean_matches[0]
                .get("confidence")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as f32;
            gallery_saved = self.maybe_save_recognized_image(&matched_names[0], &resolved, score);
        }

        let mut unique_names = Vec::new();
        for name in &matched_names {
            if !unique_names.contains(name) {
                unique_names.push(name.clone());
            }
        }
        let matched_profiles: Vec<Value> = unique_names
            .iter()
            .filter_map(|n| self.public_profile_display(n))
            .collect();
        let db_status = if !matched_names.is_empty() {
            "MATCHED"
        } else if clean_matches.is_empty() {
            "NO_FACE_DETECTED"
        } else {
            "NOT_IN_DATABASE"
        };
        let ocr_chunks = if db_status == "NO_FACE_DETECTED" {
            build_ocr_document_chunks(&self.cfg, &resolved, 3).ok()
        } else {
            None
        };

        let mut enroll_sess = Map::new();
        enroll_sess.insert(
            "source_image_path".to_string(),
            Value::String(resolved.to_string_lossy().to_string()),
        );
        enroll_sess.insert(
            "file".to_string(),
            Value::String(
                resolved
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string(),
            ),
        );
        if let Some(first_box) = clean_matches.first().and_then(|m| m.get("box_xywh")) {
            enroll_sess.insert("face_box_xywh".to_string(), first_box.clone());
        }
        if let Ok((w, h)) = image::image_dimensions(&resolved) {
            enroll_sess.insert(
                "image_dimensions".to_string(),
                json!({ "width": w, "height": h }),
            );
        }
        enroll_sess.insert("matched_identities".to_string(), json!(matched_names));
        let enroll_canvas_link = save_canvas_session(&self.cfg, "enroll", enroll_sess)
            .ok()
            .map(|id| self.canvas_href("enroll", &id));
        let enroll_canvas_md = enroll_canvas_link
            .as_ref()
            .map(|l| format!("[Open in Enrollment Canvas]({l})"));

        self.cache_identification(&resolved, safe_threshold, &clean_matches);
        json!({
            "file": resolved.file_name().and_then(|s| s.to_str()).unwrap_or(""),
            "database_status": db_status,
            "faces_detected": clean_matches.len(),
            "matched_identities": matched_names,
            "matched_profiles": matched_profiles,
            "ocr_document_chunks": ocr_chunks,
            "display_instruction": build_display_instruction(db_status),
            "canvas_link": enroll_canvas_link,
            "canvas_markdown_link": enroll_canvas_md,
            "gallery_image_saved": gallery_saved,
            "applied_threshold": (f64::from(safe_threshold) * 10000.0).round() / 10000.0,
            "matches_count": clean_matches.len(),
            "matches": clean_matches,
            "deduplicated": false,
        })
    }

    pub fn tool_request_enrollment(
        &self,
        identity: &str,
        image_path: &str,
        proposed_metadata: &str,
        notes: &str,
    ) -> Value {
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        let meta = parse_proposed_metadata(proposed_metadata);
        let mut res = self.create_enrollment_request(identity, &resolved, meta, notes);
        let mut sess = Map::new();
        sess.insert(
            "source_image_path".to_string(),
            Value::String(resolved.to_string_lossy().to_string()),
        );
        sess.insert(
            "suggested_identity".to_string(),
            Value::String(identity.trim().to_string()),
        );
        if let Ok(cid) = save_canvas_session(&self.cfg, "enroll", sess)
            && let Some(obj) = res.as_object_mut()
        {
            let link = self.canvas_href("enroll", &cid);
            obj.insert("canvas_link".to_string(), Value::String(link.clone()));
            obj.insert(
                "canvas_markdown_link".to_string(),
                Value::String(format!("[Open in Enrollment Canvas]({link})")),
            );
        }
        res
    }

    pub fn tool_request_update_metadata(
        &self,
        identity: &str,
        proposed_metadata: &str,
        notes: &str,
        admin_key: &str,
    ) -> Value {
        let parsed = parse_proposed_metadata(proposed_metadata);
        if self.verify_admin(admin_key) {
            let clean = identity.trim();
            let meta_file = self
                .cfg
                .profile_dir
                .join(profile_slug(clean))
                .join("metadata.json");
            let Ok(text) = fs::read_to_string(&meta_file) else {
                return json!({
                    "status": "not_found",
                    "reason": format!("Identity '{clean}' not found."),
                });
            };
            let mut meta = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            merge_profile_metadata(&mut meta, &parsed);
            if let Ok(pretty) = serde_json::to_string_pretty(&Value::Object(meta.clone())) {
                let _ = fs::write(&meta_file, pretty);
            }
            return json!({
                "status": "updated_by_admin",
                "identity": clean,
                "metadata": Value::Object(meta),
            });
        }
        self.create_metadata_update_request(identity, parsed, notes)
    }

    pub fn tool_enroll_named_identity(
        &self,
        identity: &str,
        image_path: &str,
        admin_key: &str,
        proposed_metadata: &str,
    ) -> Value {
        static NAME_RE: OnceLock<Regex> = OnceLock::new();
        let name_re = NAME_RE
            .get_or_init(|| Regex::new(r"\A[A-Za-z][A-Za-z0-9 .'-]{0,79}\z").expect("regex"));
        let clean = self.canonical_identity(identity);
        if !name_re.is_match(&clean) {
            return json!({
                "status": "rejected",
                "reason": "Identity must be a plain name.",
                "identity": clean,
            });
        }
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        if !self.verify_admin(admin_key) {
            let meta = parse_proposed_metadata(proposed_metadata);
            return self.create_enrollment_request(&clean, &resolved, meta, "");
        }

        if let Ok(existing) =
            self.recognize_path(&resolved, self.engine.default_identify_threshold())
        {
            let known: Vec<Value> = existing
                .into_iter()
                .filter(|m| m.get("identity").and_then(Value::as_str) != Some("Unknown"))
                .collect();
            if !known.is_empty() {
                return json!({
                    "status": "rejected",
                    "reason": "The image already matches an enrolled identity; no rename was performed.",
                    "existing_matches": known,
                });
            }
        }

        let (primary_bytes, primary_fname) = match self.engine.primary_face_bytes(&resolved) {
            Ok(x) => x,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
        let stats = match self.learn_bytes(
            &primary_bytes,
            self.engine.default_identify_threshold(),
            Some(&primary_fname),
        ) {
            Ok(s) => s,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };

        let mut created = Vec::new();
        if let Some(arr) = stats.get("details").and_then(Value::as_array) {
            for d in arr {
                if d.get("status").and_then(Value::as_str) == Some("new")
                    && let Some(gen_id) = d.get("identity").and_then(Value::as_str)
                {
                    let _ = self.store.rename_identity(gen_id, &clean);
                    created.push(gen_id.to_string());
                }
            }
        }
        if !created.is_empty() {
            self.sync_profile_folder(&clean, Some(&resolved));
            self.clear_identification_cache();
        }
        json!({
            "status": if !created.is_empty() { "enrolled_by_admin" } else { "unchanged" },
            "identity": clean,
            "role": "admin",
            "generated_identities": created,
            "details": stats["details"],
        })
    }

    pub fn tool_enroll_or_learn(&self, image_path: &str, threshold: f32, admin_key: &str) -> Value {
        if !self.verify_admin(admin_key) {
            return json!({
                "status": "rejected",
                "reason": "Direct unsupervised learning is restricted to Admins. Guest users must use arkib_request_enrollment.",
            });
        }
        let resolved = match self.resolve_image_path(image_path) {
            Ok(p) => p,
            Err(reason) => return json!({ "status": "unresolved", "reason": reason }),
        };
        let safe_threshold = threshold.max(self.engine.default_identify_threshold());
        let (primary_bytes, primary_fname) = match self.engine.primary_face_bytes(&resolved) {
            Ok(x) => x,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
        let stats = match self.learn_bytes(&primary_bytes, safe_threshold, Some(&primary_fname)) {
            Ok(s) => s,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
        if let Some(arr) = stats.get("details").and_then(Value::as_array) {
            for d in arr {
                if let Some(gen_id) = d.get("identity").and_then(Value::as_str) {
                    self.sync_profile_folder(gen_id, Some(&resolved));
                }
            }
        }
        self.clear_identification_cache();
        stats
    }

    pub fn tool_list_pending_requests(&self, status: &str) -> Value {
        let clean_status = if status.trim().is_empty() {
            "pending".to_string()
        } else {
            status.trim().to_ascii_lowercase()
        };
        let all_reqs = self.load_pending_requests();
        let mut filtered: Vec<Value> = all_reqs
            .values()
            .filter(|r| {
                clean_status == "all"
                    || r.get("status").and_then(Value::as_str) == Some(clean_status.as_str())
            })
            .cloned()
            .collect();
        filtered.sort_by(|a, b| {
            let sa = a.get("submitted_at").and_then(Value::as_str).unwrap_or("");
            let sb = b.get("submitted_at").and_then(Value::as_str).unwrap_or("");
            sa.cmp(sb)
        });

        let formatted: Vec<Value> = filtered
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let idx = i + 1;
                let ident = r.get("identity").and_then(Value::as_str).unwrap_or("");
                json!({
                    "number": idx,
                    "request_id": r["request_id"],
                    "type": r.get("type").and_then(Value::as_str).unwrap_or("enrollment"),
                    "identity": ident,
                    "status": r["status"],
                    "submitted_at": r["submitted_at"],
                    "quick_approve": format!("approve {idx} (or 'approve {ident}')"),
                    "quick_reject": format!("reject {idx} (or 'reject {ident}')"),
                    "proposed_metadata": r.get("proposed_metadata").cloned().unwrap_or_else(|| json!({})),
                    "notes": r.get("notes").and_then(Value::as_str).unwrap_or(""),
                })
            })
            .collect();
        json!({
            "total_requests": formatted.len(),
            "filter_status": clean_status,
            "instructions": "To approve or reject, simply say 'approve 1', 'approve [Name]', 'approve latest', or 'reject 1'.",
            "requests": formatted,
        })
    }

    pub fn tool_review_pending_request(
        &self,
        request_id: &str,
        action: &str,
        admin_key: &str,
        comment: &str,
    ) -> Value {
        self.review_pending_request_with_opts(request_id, action, admin_key, comment, true)
    }

    pub fn review_pending_request_with_opts(
        &self,
        request_id: &str,
        action: &str,
        admin_key: &str,
        comment: &str,
        add_to_lexicon: bool,
    ) -> Value {
        if !self.verify_admin(admin_key) {
            return json!({
                "status": "unauthorized",
                "reason": "Invalid or missing admin_key.",
            });
        }
        let act = action.trim().to_ascii_lowercase();
        if act != "approve" && act != "reject" {
            return json!({ "status": "rejected", "reason": "Action must be 'approve' or 'reject'." });
        }

        let target_key_opt = {
            let _guard = self.pending_lock.lock().expect("pending lock");
            let reqs = fs::read_to_string(&self.cfg.pending_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            let raw = request_id.trim();
            if reqs.contains_key(raw) {
                Some(raw.to_string())
            } else {
                let mut pending: Vec<(String, Value)> = reqs
                    .into_iter()
                    .filter(|(_, v)| v.get("status").and_then(Value::as_str) == Some("pending"))
                    .collect();
                pending.sort_by(|a, b| {
                    let sa =
                        a.1.get("submitted_at")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                    let sb =
                        b.1.get("submitted_at")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                    sa.cmp(sb)
                });
                if raw.eq_ignore_ascii_case("latest") {
                    pending.last().map(|(k, _)| k.clone())
                } else if let Ok(num) = raw.parse::<usize>()
                    && num >= 1
                    && num <= pending.len()
                {
                    Some(pending[num - 1].0.clone())
                } else {
                    pending
                        .into_iter()
                        .find(|(_, v)| {
                            v.get("identity")
                                .and_then(Value::as_str)
                                .is_some_and(|n| n.eq_ignore_ascii_case(raw))
                        })
                        .map(|(k, _)| k)
                }
            }
        };

        let Some(req_key) = target_key_opt else {
            return json!({ "status": "not_found", "reason": format!("Pending request '{request_id}' not found.") });
        };

        let req_obj = {
            let _guard = self.pending_lock.lock().expect("pending lock");
            let reqs = fs::read_to_string(&self.cfg.pending_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            reqs.get(&req_key).cloned()
        };
        let Some(mut req) = req_obj else {
            return json!({ "status": "not_found", "reason": "Request vanished." });
        };

        let req_type = req
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("enrollment")
            .to_string();
        let identity = req
            .get("identity")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let proposed = req
            .get("proposed_metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let mut extra_result: Option<Value> = None;
        if act == "approve" {
            if req_type == "enrollment" || req_type == "face_enrollment" {
                let staged_path = req
                    .get("staged_image_path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from);
                if let Some(ref p) = staged_path
                    && p.is_file()
                {
                    let res = self.tool_enroll_named_identity(
                        &identity,
                        &p.to_string_lossy(),
                        &self.cfg.admin_key,
                        "",
                    );
                    let st = res.get("status").and_then(Value::as_str).unwrap_or("");
                    if st != "enrolled_by_admin" && st != "unchanged" {
                        // If face already matches an enrolled identity or adding photo to existing identity, fallback to admin_add_profile_image
                        let add_res = self.admin_add_profile_image(&identity, p);
                        if add_res.get("status").and_then(Value::as_str) != Some("image_added") {
                            return res;
                        }
                    }
                }
                if !proposed.is_empty() {
                    let meta_str =
                        serde_json::to_string(&Value::Object(proposed)).unwrap_or_default();
                    let _ = self.tool_request_update_metadata(
                        &identity,
                        &meta_str,
                        "",
                        &self.cfg.admin_key,
                    );
                }
            } else if req_type == "ocr_correction" {
                let doc_slug = req.get("document_slug").and_then(Value::as_str);
                let doc_title =
                    req.get("document_title")
                        .and_then(Value::as_str)
                        .or(if identity.is_empty() {
                            None
                        } else {
                            Some(identity.as_str())
                        });
                let edited_jawi = req
                    .get("edited_jawi_text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let edited_rumi = req
                    .get("edited_rumi_text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let notes = req.get("notes").and_then(Value::as_str).unwrap_or("");
                let pairs: Vec<LexiconPair> = req
                    .get("lexicon_suggestions")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                match apply_ocr_edit_to_archive(
                    &self.cfg,
                    doc_slug,
                    doc_title,
                    edited_jawi,
                    edited_rumi,
                    notes,
                    &pairs,
                    add_to_lexicon,
                ) {
                    Ok(v) => extra_result = Some(v),
                    Err(reason) => {
                        return json!({ "status": "error", "reason": reason });
                    }
                }
            } else if !proposed.is_empty() {
                let meta_str = serde_json::to_string(&Value::Object(proposed)).unwrap_or_default();
                let res = self.tool_request_update_metadata(
                    &identity,
                    &meta_str,
                    "",
                    &self.cfg.admin_key,
                );
                if res.get("status").and_then(Value::as_str) != Some("updated_by_admin") {
                    return res;
                }
            }
        }

        let final_status = if act == "approve" {
            "approved"
        } else {
            "rejected"
        };
        if let Some(obj) = req.as_object_mut() {
            obj.insert(
                "status".to_string(),
                Value::String(final_status.to_string()),
            );
            obj.insert(
                "reviewed_at".to_string(),
                Value::String(Utc::now().to_rfc3339()),
            );
            obj.insert(
                "review_comment".to_string(),
                Value::String(comment.to_string()),
            );
        }
        self.append_audit_history(&req);
        self.cleanup_staged_request_images(&req_key);

        {
            let _guard = self.pending_lock.lock().expect("pending lock");
            let mut reqs = fs::read_to_string(&self.cfg.pending_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            reqs.remove(&req_key);
            self.save_pending_requests_unlocked(&reqs);
        }

        json!({
            "status": final_status,
            "request_id": req_key,
            "identity": identity,
            "type": req_type,
            "details": extra_result,
        })
    }

    pub fn tool_rename_identity(
        &self,
        old_identity: &str,
        new_identity: &str,
        admin_key: &str,
    ) -> Value {
        if !self.verify_admin(admin_key) {
            return json!({
                "status": "unauthorized",
                "reason": "Only Administrators can rename identities. Please provide valid admin_key.",
            });
        }
        let old_clean = old_identity.trim();
        let new_clean = new_identity.trim();
        if let Err(e) = self.store.rename_identity(old_clean, new_clean) {
            return json!({ "status": "error", "reason": e });
        }

        let old_slug = profile_slug(old_clean);
        let new_slug = profile_slug(new_clean);
        let old_pdir = self.cfg.profile_dir.join(&old_slug);
        let new_pdir = self.cfg.profile_dir.join(&new_slug);
        if old_pdir.exists() && !old_slug.eq_ignore_ascii_case(&new_slug) {
            if new_pdir.exists() {
                return json!({
                    "status": "conflict",
                    "reason": format!("A profile folder already exists for '{new_clean}'."),
                });
            }
            let _ = fs::rename(&old_pdir, &new_pdir);
        }

        let old_wdir = self.cfg.profile_web_dir.join(&old_slug);
        let new_wdir = self.cfg.profile_web_dir.join(&new_slug);
        if old_wdir.exists() && !old_slug.eq_ignore_ascii_case(&new_slug) {
            if new_wdir.exists() {
                return json!({
                    "status": "conflict",
                    "reason": format!("A web profile folder already exists for '{new_clean}'."),
                });
            }
            let _ = fs::rename(&old_wdir, &new_wdir);
        }

        self.sync_profile_folder(new_clean, None);
        self.clear_identification_cache();
        json!({
            "status": "updated",
            "old_identity": old_clean,
            "new_identity": new_clean,
        })
    }

    pub fn tool_list_identities(&self) -> Value {
        let counts: BTreeMap<String, usize> = self.store.list_counts();
        let total: usize = counts.values().sum();
        let mut by_group: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for name in counts.keys() {
            let slug = profile_slug(name);
            let meta_path = self.cfg.profile_dir.join(&slug).join("metadata.json");
            let grp = fs::read_to_string(&meta_path)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.get("group").and_then(Value::as_str).map(String::from))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Unassigned".to_string());
            by_group.entry(grp).or_default().push(name.clone());
        }
        let groups = list_people_groups(&self.cfg);
        json!({
            "total_vectors": total,
            "identities": counts,
            "people_groups": groups,
            "identities_by_group": by_group,
        })
    }

    pub async fn tool_search_identity(
        &self,
        identity: &str,
        query: &str,
        limit: i64,
        photos_only: bool,
    ) -> Value {
        let known_counts = self.store.list_counts();
        let known_names: Vec<String> = known_counts.keys().cloned().collect();

        let mut requested = identity.trim().to_string();
        let mut effective_query = query.trim().to_string();

        // Recover gracefully if the LLM placed the person's name inside `query` and left `identity` empty
        // (common with colloquial Bahasa Malaysia prompts like "tunjuk 2 gambar Lando Zawawi pakai songkok").
        if requested.is_empty() && !effective_query.is_empty() {
            let q_low = effective_query.to_ascii_lowercase();
            let q_norm = normalize_alnum_lower(&effective_query);
            let mut matched_name: Option<String> = known_names
                .iter()
                .filter(|n| {
                    let nl = n.to_ascii_lowercase();
                    let nn = normalize_alnum_lower(n);
                    q_low.contains(&nl) || (!nn.is_empty() && q_norm.contains(&nn))
                })
                .max_by_key(|n| n.len())
                .cloned();
            if matched_name.is_none() {
                matched_name = Some(effective_query.clone());
            }
            if let Some(name) = matched_name {
                // Strip the matched name from effective_query so leftover words remain as the visual filter.
                let nl = name.to_ascii_lowercase();
                if let Some(pos) = q_low.find(&nl) {
                    let mut rest = String::new();
                    rest.push_str(&effective_query[..pos]);
                    rest.push(' ');
                    rest.push_str(&effective_query[pos + nl.len()..]);
                    effective_query = rest.trim().to_string();
                } else if q_low == nl {
                    effective_query.clear();
                }
                requested = name;
            }
        }

        if requested.is_empty() {
            return json!({ "status": "rejected", "reason": "Provide an identity name." });
        }
        let norm_req = normalize_alnum_lower(&requested);

        let mut canonical = known_names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(&requested))
            .cloned();
        if canonical.is_none() && !norm_req.is_empty() {
            canonical = known_names
                .iter()
                .find(|n| normalize_alnum_lower(n) == norm_req)
                .cloned();
        }
        if canonical.is_none() {
            let req_low = requested.to_ascii_lowercase();
            let partial: Vec<String> = known_names
                .iter()
                .filter(|n| {
                    n.to_ascii_lowercase().contains(&req_low)
                        || (!norm_req.is_empty() && normalize_alnum_lower(n).contains(&norm_req))
                })
                .cloned()
                .collect();
            if partial.len() == 1 {
                canonical = Some(partial[0].clone());
            } else if partial.len() > 1 {
                return json!({
                    "status": "ambiguous",
                    "identity": requested,
                    "matching_identities": partial,
                });
            } else {
                // Handle the reverse case: LLM put "Lando Zawawi pakai songkok" inside `identity`.
                if let Some(found) = known_names
                    .iter()
                    .filter(|n| {
                        let nl = n.to_ascii_lowercase();
                        let nn = normalize_alnum_lower(n);
                        req_low.contains(&nl) || (!nn.is_empty() && norm_req.contains(&nn))
                    })
                    .max_by_key(|n| n.len())
                    .cloned()
                {
                    let nl = found.to_ascii_lowercase();
                    if effective_query.is_empty()
                        && let Some(pos) = req_low.find(&nl)
                    {
                        let mut rest = String::new();
                        rest.push_str(&requested[..pos]);
                        rest.push(' ');
                        rest.push_str(&requested[pos + nl.len()..]);
                        effective_query = rest.trim().to_string();
                    }
                    canonical = Some(found);
                }
            }
        }
        let Some(canonical) = canonical else {
            return json!({
                "status": "not_found",
                "identity": requested,
                "available_identities": known_names,
            });
        };

        if let Some(mut display_profile) = self.public_profile_display(&canonical) {
            let clean_query = effective_query.trim();
            let mut imgs = display_profile["images"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if !clean_query.is_empty() {
                imgs = self
                    .filter_profile_images(&canonical, imgs, clean_query)
                    .await;
            }
            let max_photos = limit.max(0) as usize;
            if max_photos > 0 && imgs.len() > max_photos {
                imgs.truncate(max_photos);
            }
            let matched_count = imgs.len();
            display_profile["images"] = Value::Array(imgs);
            if let Some(obj) = display_profile.as_object_mut() {
                obj.remove("public_other_details");
            }
            let formatted_md = format_profile_markdown(&display_profile, photos_only);

            let instruction = if !clean_query.is_empty() && matched_count == 0 {
                format!(
                    "No stored photo for {canonical} matched '{clean_query}'. Tell the user clearly that no matching photo was found in the database."
                )
            } else if photos_only {
                "Output formatted_markdown verbatim without adding tables or private data."
                    .to_string()
            } else {
                "Output formatted_markdown verbatim as your reply (you may add 1 short intro sentence in the user's language). Never omit the Profile or Photos tables and never show private data."
                    .to_string()
            };

            return json!({
                "status": "found",
                "identity": canonical,
                "database_only": true,
                "query_applied": if clean_query.is_empty() { Value::Null } else { Value::String(clean_query.to_string()) },
                "limit_applied": if max_photos > 0 { json!(max_photos) } else { Value::Null },
                "photos_only": photos_only,
                "matched_image_count": matched_count,
                "formatted_markdown": formatted_md,
                "display_instruction": instruction,
            });
        }

        let pts = self.store.points_by_identity(&canonical);
        json!({
            "status": "found",
            "identity": canonical,
            "database_only": true,
            "vector_count": pts.len(),
            "records": pts.iter().map(|p| json!({
                "point_id": p.id,
                "database_payload": { "identity": p.identity, "filename": p.filename, "crop_path": p.crop_path },
            })).collect::<Vec<_>>(),
        })
    }

    pub fn tool_delete_identity(
        &self,
        identity: &str,
        purge_files: bool,
        admin_key: &str,
    ) -> Value {
        if !self.verify_admin(admin_key) {
            return json!({
                "status": "unauthorized",
                "reason": "Only Administrators can delete identities. Please provide valid admin_key.",
            });
        }
        let clean = self.canonical_identity(identity);
        let removed_vectors = match self.store.delete_identity(&clean) {
            Ok(n) => n,
            Err(e) => return json!({ "status": "error", "reason": e }),
        };
        if purge_files {
            let slug = profile_slug(&clean);
            let _ = fs::remove_dir_all(self.cfg.profile_dir.join(&slug));
            let _ = fs::remove_dir_all(self.cfg.profile_web_dir.join(&slug));
        }
        self.clear_identification_cache();
        json!({
            "status": "deleted",
            "identity": clean,
            "removed_vectors": removed_vectors,
        })
    }

    // ─── Admin Portal Helpers ───────────────────────────────────────────────

    pub fn admin_profile_identity(&self, slug: &str) -> Option<String> {
        let clean = slug.trim();
        self.store
            .list_counts()
            .into_keys()
            .find(|identity| profile_slug(identity) == clean)
    }

    pub fn admin_profile_record(&self, identity: &str) -> Value {
        let count = self.store.count_by_identity(identity);
        self.admin_profile_record_with_count(identity, count)
    }

    pub fn admin_profile_record_with_count(&self, identity: &str, vector_count: usize) -> Value {
        let slug = profile_slug(identity);
        let pdir = self.cfg.profile_dir.join(&slug);
        let meta_file = pdir.join("metadata.json");
        let metadata: Map<String, Value> = fs::read_to_string(&meta_file)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        let mut meta_images_by_name: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        if let Some(arr) = metadata.get("images").and_then(Value::as_array) {
            for item in arr {
                if let Some(obj) = item.as_object() {
                    let pname = obj
                        .get("profile_path")
                        .or_else(|| obj.get("filename"))
                        .and_then(Value::as_str)
                        .and_then(|s| Path::new(s).file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    if !pname.is_empty() {
                        meta_images_by_name.insert(pname, obj.clone());
                    }
                }
            }
        }

        let photo_meta_map = parse_photo_meta_map(&metadata);
        let mut images = Vec::new();
        let images_dir = pdir.join("images");
        if let Ok(entries) = fs::read_dir(&images_dir) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for img_path in paths {
                if !img_path.is_file() || !is_image_ext(&img_path) {
                    continue;
                }
                let stem = img_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if stem.contains("_primary") || stem.contains("crop") || stem.contains("face_crop")
                {
                    continue;
                }
                if let Ok(dims) = image::image_dimensions(&img_path)
                    && dims.0.max(dims.1) <= 160
                {
                    continue;
                }
                let fname = img_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let img_meta = meta_images_by_name.get(&fname);
                let pmeta = photo_meta_map.get(&fname).cloned().unwrap_or_default();
                let field = |k: &str| -> String {
                    img_meta
                        .and_then(|m| m.get(k))
                        .or_else(|| metadata.get(k))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                images.push(json!({
                    "filename": fname,
                    "url": format!("/admin/profile-images/{slug}/{fname}"),
                    "description": field("description"),
                    "photograph_by": field("photograph_by"),
                    "location": field("location"),
                    "date": field("date"),
                    "time": field("time"),
                    "tags": pmeta.tags,
                    "caption_ms": pmeta.caption_ms,
                    "caption_en": pmeta.caption_en,
                    "guest_visible": pmeta.guest_visible,
                    "tagged_at": pmeta.tagged_at,
                }));
            }
        }

        let mut raw_notes = metadata
            .get("notes")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if raw_notes.starts_with("Only database-backed fields are listed.") {
            raw_notes.clear();
        }
        let get_str = |k: &str| -> String {
            metadata
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };

        let guest_vis = crate::metadata::normalize_guest_visibility(
            metadata.get("guest_visibility").and_then(Value::as_str),
        );
        let stored_primary = get_str("primary_photo");
        let chosen_photo: Option<String> = if !stored_primary.is_empty()
            && images
                .iter()
                .any(|im| im.get("filename").and_then(Value::as_str) == Some(stored_primary.as_str()))
        {
            Some(stored_primary.clone())
        } else {
            images
                .first()
                .and_then(|im| im.get("filename").and_then(Value::as_str))
                .map(String::from)
        };
        let port = self.cfg.port;
        let (public_photo_url, staff_photo_url) = if let Some(ref fname) = chosen_photo {
            let ppath = images_dir.join(fname);
            let ver = fs::metadata(&ppath)
                .ok()
                .and_then(|m| {
                    let secs = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    Some(format!("{}_{}", m.len(), secs))
                })
                .unwrap_or_else(|| "1".to_string());
            let pub_url = if guest_vis == "public_archive" {
                format!("http://localhost:{port}/public/profile-photo/{slug}?v={ver}")
            } else {
                String::new()
            };
            let exp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
                + 900;
            let sig = crate::admin::sign_staff_profile_photo_token(
                &self.cfg.admin_key,
                &slug,
                fname,
                exp,
            );
            let stf_url = format!(
                "http://localhost:{port}/staff/profile-photo/{slug}/{fname}?exp={exp}&sig={sig}&v={ver}"
            );
            (pub_url, stf_url)
        } else {
            (String::new(), String::new())
        };

        json!({
            "slug": slug,
            "identity": identity,
            "group": get_str("group"),
            "group_slug": get_str("group_slug"),
            "description": get_str("description"),
            "photograph_by": get_str("photograph_by"),
            "location": get_str("location"),
            "date": get_str("date"),
            "time": get_str("time"),
            "address": get_str("address"),
            "notes": raw_notes,
            "guest_visibility": guest_vis,
            "primary_photo": chosen_photo.unwrap_or_default(),
            "public_photo_url": public_photo_url,
            "staff_photo_url": staff_photo_url,
            "photo_meta": serde_json::to_value(&photo_meta_map).unwrap_or_else(|_| json!({})),
            "other_details": Value::Object(normalize_other_details(metadata.get("other_details"))),
            "vector_count": vector_count,
            "images": images,
        })
    }

    /// Calls local Ollama vision model (`qwen3-vl:4b`) with structured JSON schema output
    /// (`temperature: 0`) to generate normalized snake_case visual tags plus concise BM (DBP) & EN captions.
    pub async fn auto_tag_profile_photo(&self, image_path: &Path) -> Result<PhotoMeta, String> {
        let p = image_path.to_path_buf();
        let b64 = tokio::task::spawn_blocking(move || -> Result<String, String> {
            let img = image::open(&p).map_err(|e| format!("Failed to open image: {e}"))?;
            let (w, h) = (img.width(), img.height());
            let resized = if w.max(h) > 768 {
                img.resize(768, 768, image::imageops::FilterType::Lanczos3)
            } else {
                img
            };
            let rgb = resized.to_rgb8();
            let mut buf = std::io::Cursor::new(Vec::new());
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
            enc.encode_image(&rgb)
                .map_err(|e| format!("JPEG encode failed: {e}"))?;
            use base64::Engine as _;
            Ok(base64::engine::general_purpose::STANDARD.encode(buf.into_inner()))
        })
        .await
        .map_err(|e| format!("Image prep task failed: {e}"))??;

        let schema = json!({
            "type": "object",
            "properties": {
                "tags": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "caption_ms": { "type": "string" },
                "caption_en": { "type": "string" }
            },
            "required": ["tags", "caption_ms", "caption_en"]
        });

        let prompt = "Analyze this archival portrait photo and return JSON with:\n\
            1. \"tags\": 6-14 concise lowercase snake_case visual tags describing only clearly visible attributes: gender/age group if apparent (e.g. male, female, adult), headwear (songkok, tudung, cap, hat), clothing type and color (batik, baju_melayu, green_shirt, black_shirt, suit, jacket), hair length/color (long_hair, short_hair, black_hair), facial hair (mustache, goatee, beard), eyewear (glasses), framing (portrait, headshot, full_body), and background/setting (white_background, outdoor, indoor).\n\
            2. \"caption_ms\": one concise factual sentence in standard Bahasa Melayu Malaysia (DBP, no Indonesian words).\n\
            3. \"caption_en\": one concise factual sentence in English.\n\
            Do not guess names or unseen attributes.";

        let body = json!({
            "model": self.cfg.vision_model,
            "stream": false,
            "think": false,
            "keep_alive": "30m",
            "format": schema,
            "options": {
                "temperature": 0,
                "num_predict": 512,
                "num_ctx": 4096
            },
            "messages": [{
                "role": "user",
                "content": prompt,
                "images": [b64],
            }],
        });

        let resp = self
            .http
            .post(&self.cfg.ollama_url)
            .timeout(std::time::Duration::from_secs(180))
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Ollama vision request failed (is Ollama running?): {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Ollama returned HTTP {}", resp.status()));
        }
        let data: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Ollama response JSON: {e}"))?;
        let raw_content = data
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let parsed: Value = serde_json::from_str(raw_content)
            .map_err(|e| format!("Failed to parse structured tag JSON: {e}"))?;
        let raw_tags: Vec<String> = parsed
            .get("tags")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let caption_ms = parsed
            .get("caption_ms")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let caption_en = parsed
            .get("caption_en")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        Ok(PhotoMeta {
            tags: normalize_photo_tags(&raw_tags),
            caption_ms,
            caption_en,
            guest_visible: false,
            tagged_at: chrono::Utc::now().to_rfc3339(),
        })
    }

    pub fn admin_add_profile_image(&self, identity: &str, image_path: &Path) -> Value {
        let clean = self.canonical_identity(identity);
        if clean.is_empty() || !image_path.is_file() {
            return json!({ "status": "rejected", "reason": "Identity and image are required." });
        }
        if let Ok(existing) =
            self.recognize_path(image_path, self.engine.default_identify_threshold())
        {
            let known: HashSet<String> = existing
                .iter()
                .filter_map(|m| m.get("identity").and_then(Value::as_str))
                .filter(|&id| id != "Unknown")
                .map(String::from)
                .collect();
            if !known.is_empty() && !known.contains(&clean) {
                let mut sorted: Vec<String> = known.into_iter().collect();
                sorted.sort();
                return json!({
                    "status": "rejected",
                    "reason": "The image matches a different enrolled identity.",
                    "matches": sorted,
                });
            }
        }
        let (primary_bytes, primary_fname) = match self.engine.primary_face_bytes(image_path) {
            Ok(x) => x,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
        // Use a high deduplication threshold (0.995) because cross-identity conflict was already checked above;
        // this guarantees every distinct face angle/photo added by an Admin stores a new 768-D vector.
        let stats = match self.learn_bytes(&primary_bytes, 0.995, Some(&primary_fname)) {
            Ok(s) => s,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
        let mut vectors_added = 0usize;
        if let Some(arr) = stats.get("details").and_then(Value::as_array) {
            for d in arr {
                if d.get("status").and_then(Value::as_str) == Some("new")
                    && let Some(gen_id) = d.get("identity").and_then(Value::as_str)
                {
                    let _ = self.store.rename_identity(gen_id, &clean);
                    vectors_added += 1;
                }
            }
        }
        self.sync_profile_folder(&clean, Some(image_path));
        self.clear_identification_cache();
        let total_vectors = self.store.count_by_identity(&clean);
        json!({
            "status": "image_added",
            "identity": clean,
            "vectors_added": vectors_added,
            "vector_count": total_vectors,
            "details": stats["details"],
        })
    }

    /// Rebuilds the entire face vector store using the active encoder (e.g., when upgrading from
    /// 768-D CLIP to 512-D MobileFaceNet) from `data/interim/store-faces/originals/<Identity>/*`
    /// and fallback `data/processed/profiles/<slug>/images/*`.
    pub fn reindex_faces_from_originals(&self) -> Result<Value, String> {
        let model = self.engine.face_model_name();
        let dim = self.engine.face_embedding_dim();
        let originals_root = self.cfg.store_faces_dir.join("originals");

        let mut sources: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(&originals_root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                let mut imgs: Vec<PathBuf> = fs::read_dir(&p)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|f| f.is_file() && is_image_ext(f))
                    .collect();
                imgs.sort();
                if !imgs.is_empty() {
                    sources.insert(name.to_string(), imgs);
                }
            }
        }
        // Fallback: also include any enrolled profile folder images not in originals/
        if let Ok(entries) = fs::read_dir(&self.cfg.profile_dir) {
            for entry in entries.flatten() {
                let pdir = entry.path();
                let meta_path = pdir.join("metadata.json");
                let Ok(raw) = fs::read_to_string(&meta_path) else {
                    continue;
                };
                let Ok(meta) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                let identity = meta
                    .get("identity")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if identity.is_empty() || sources.contains_key(identity) {
                    continue;
                }
                let img_dir = pdir.join("images");
                let mut imgs: Vec<PathBuf> = fs::read_dir(&img_dir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|f| f.is_file() && is_image_ext(f))
                    .collect();
                imgs.sort();
                if !imgs.is_empty() {
                    sources.insert(identity.to_string(), imgs);
                }
            }
        }
        if sources.is_empty() {
            return Err("No source face images found under data/interim/store-faces/originals/ or data/processed/profiles/.".to_string());
        }

        self.store.reset_for_model(model, dim)?;
        let mut reindexed_vectors = 0usize;
        let mut reindexed_people = 0usize;

        for (identity, imgs) in &sources {
            let mut person_vecs = 0usize;
            for img_path in imgs {
                let Ok(faces) = self.engine.extract_features_from_path(img_path) else {
                    continue;
                };
                let Some(best) = faces
                    .into_iter()
                    .filter(|f| f.embedding.len() == dim)
                    .max_by_key(|f| {
                        i64::from(f.box_xywh[2].max(0)) * i64::from(f.box_xywh[3].max(0))
                    })
                else {
                    continue;
                };
                let fname = img_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("face.jpg")
                    .to_string();
                let pt = FacePoint::new(
                    Uuid::new_v4().to_string(),
                    identity.clone(),
                    fname,
                    img_path.to_string_lossy().to_string(),
                    best.embedding,
                );
                if self.store.upsert(pt).is_ok() {
                    person_vecs += 1;
                    reindexed_vectors += 1;
                }
            }
            if person_vecs > 0 {
                reindexed_people += 1;
            }
        }
        self.clear_identification_cache();
        Ok(json!({
            "status": "reindexed",
            "embedding_model": model,
            "embedding_dim": dim,
            "reindexed_identities": reindexed_people,
            "reindexed_vectors": reindexed_vectors,
        }))
    }

    /// Pure-Rust batch enrollment from `<root>/<Identity Name>/*.jpg` directories.
    pub fn enroll_directory(&self, dir: &Path) -> Result<Value, String> {
        if !dir.is_dir() {
            return Err(format!("Directory not found: {}", dir.display()));
        }
        let mut enrolled = 0usize;
        let mut skipped = 0usize;
        let mut errors = Vec::new();
        let mut subdirs: Vec<PathBuf> = fs::read_dir(dir)
            .map_err(|e| format!("Failed reading {}: {e}", dir.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();

        for person_dir in subdirs {
            let Some(identity) = person_dir.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let mut imgs: Vec<PathBuf> = fs::read_dir(&person_dir)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_image_ext(p))
                .collect();
            imgs.sort();
            for img_path in imgs {
                let res = self.tool_enroll_named_identity(
                    identity,
                    &img_path.to_string_lossy(),
                    &self.cfg.admin_key,
                    "",
                );
                match res.get("status").and_then(Value::as_str).unwrap_or("") {
                    "enrolled_by_admin" => enrolled += 1,
                    "unchanged" | "rejected" => skipped += 1,
                    _ => errors.push(json!({
                        "identity": identity,
                        "file": img_path.display().to_string(),
                        "result": res,
                    })),
                }
            }
        }
        Ok(json!({
            "status": "completed",
            "enrolled": enrolled,
            "skipped": skipped,
            "errors": errors,
        }))
    }
}

/// Tokenizes an English or Bahasa Melayu visual search query, strips bilingual stopwords,
/// and expands Malay phrases/words into English+Malay synonym groups for instant visual_index matching.
fn expand_bilingual_query_groups(query: &str) -> Vec<Vec<String>> {
    const STOPWORDS: &[&str] = &[
        // English
        "the",
        "a",
        "an",
        "that",
        "this",
        "with",
        "in",
        "on",
        "of",
        "is",
        "are",
        "photo",
        "photos",
        "image",
        "images",
        "picture",
        "pictures",
        "show",
        "only",
        "his",
        "her",
        "their",
        "wearing",
        "wear",
        "man",
        "woman",
        "person",
        "holding",
        "hold",
        // Bahasa Melayu (Formal + Colloquial / Bahasa Pasar)
        "yang",
        "pakai",
        "memakai",
        "berpakaian",
        "gambar",
        "foto",
        "tunjuk",
        "tunjukkan",
        "papar",
        "paparkan",
        "cari",
        "carikan",
        "tolong",
        "bagi",
        "cek",
        "cekkan",
        "semak",
        "sahaja",
        "saja",
        "je",
        "jer",
        "ja",
        "ni",
        "tu",
        "la",
        "lah",
        "jap",
        "kejap",
        "nak",
        "mahu",
        "hendak",
        "dengan",
        "di",
        "dalam",
        "pada",
        "untuk",
        "tentang",
        "mengenai",
        "lelaki",
        "perempuan",
        "wanita",
        "orang",
        "dia",
        "beliau",
        "ini",
        "itu",
        "ada",
        "sedang",
        "sila",
        "boleh",
        "pegang",
        "memegang",
        "berwarna",
        "warna",
    ];
    const PHRASES: &[(&str, &[&str])] = &[
        (
            "cermin mata",
            &["cermin mata", "glasses", "spectacles", "eyewear"],
        ),
        (
            "bercermin mata",
            &["cermin mata", "glasses", "spectacles", "eyewear"],
        ),
        (
            "kaca mata",
            &["kaca mata", "glasses", "spectacles", "eyewear"],
        ),
        (
            "berkaca mata",
            &["kaca mata", "glasses", "spectacles", "eyewear"],
        ),
        ("baju petak", &["baju petak", "plaid", "checkered"]),
        ("baju berkotak", &["baju berkotak", "plaid", "checkered"]),
        ("topi lanun", &["topi lanun", "pirate"]),
        ("tali leher", &["tali leher", "tie", "necktie"]),
        ("baju melayu", &["baju melayu", "traditional", "malay"]),
        ("baju kurung", &["baju kurung", "traditional", "kurung"]),
        ("baju batik", &["batik", "shirt"]),
        ("rambut biru", &["rambut biru", "blue hair"]),
        ("luar bangunan", &["outdoor", "outside"]),
        ("dalam bangunan", &["indoor", "inside"]),
    ];
    const SYNONYMS: &[(&str, &[&str])] = &[
        ("spek", &["spek", "glasses", "spectacles", "eyewear"]),
        ("bercermin", &["bercermin", "glasses", "spectacles"]),
        ("songkok", &["songkok", "peci", "cap"]),
        ("bersongkok", &["songkok", "peci", "cap"]),
        ("kopiah", &["kopiah", "skullcap", "taqiyah", "cap"]),
        ("berkopiah", &["kopiah", "skullcap", "taqiyah", "cap"]),
        (
            "tanjak",
            &["tanjak", "tengkolok", "headgear", "traditional"],
        ),
        ("tengkolok", &["tengkolok", "tanjak", "headgear"]),
        ("serban", &["serban", "turban"]),
        ("tudung", &["tudung", "hijab", "headscarf"]),
        ("bertudung", &["tudung", "hijab", "headscarf"]),
        ("selendang", &["selendang", "shawl", "scarf"]),
        ("sampin", &["sampin", "samping", "traditional"]),
        ("kebaya", &["kebaya", "traditional"]),
        ("topi", &["topi", "hat", "cap"]),
        ("lanun", &["lanun", "pirate"]),
        ("petak", &["petak", "plaid", "checkered"]),
        ("berkotak", &["berkotak", "plaid", "checkered"]),
        ("kotak", &["kotak", "plaid", "checkered"]),
        ("baju", &["baju", "shirt", "attire", "top"]),
        ("kemeja", &["kemeja", "shirt", "collared"]),
        ("kot", &["kot", "suit", "blazer", "jacket", "coat"]),
        ("berkot", &["kot", "suit", "blazer", "jacket"]),
        ("sut", &["sut", "suit", "blazer"]),
        ("bersut", &["sut", "suit", "blazer"]),
        ("jaket", &["jaket", "jacket"]),
        ("batik", &["batik"]),
        ("seragam", &["seragam", "uniform"]),
        ("berseragam", &["seragam", "uniform"]),
        ("tentera", &["tentera", "military", "uniform"]),
        ("mikrofon", &["mikrofon", "microphone", "mic"]),
        ("pentas", &["pentas", "stage", "podium"]),
        ("podium", &["podium", "stage", "lectern"]),
        ("bendera", &["bendera", "flag"]),
        ("berucap", &["speaking", "speech", "microphone", "stage"]),
        ("bercakap", &["speaking", "talking", "microphone"]),
        ("berdiri", &["standing"]),
        ("duduk", &["sitting", "seated"]),
        ("janggut", &["janggut", "beard"]),
        ("berjanggut", &["janggut", "beard"]),
        ("misai", &["misai", "mustache", "moustache"]),
        ("bermisai", &["misai", "mustache", "moustache"]),
        ("senyum", &["senyum", "smiling", "smile"]),
        ("tersenyum", &["senyum", "smiling", "smile"]),
        ("ketawa", &["laughing", "smiling", "smile"]),
        ("hitam", &["hitam", "black"]),
        ("putih", &["putih", "white"]),
        ("biru", &["biru", "blue"]),
        ("hijau", &["hijau", "green"]),
        ("merah", &["merah", "red"]),
        ("kuning", &["kuning", "yellow"]),
        ("kelabu", &["kelabu", "gray", "grey"]),
        ("coklat", &["coklat", "brown"]),
        ("emas", &["emas", "gold", "golden"]),
        ("ungu", &["ungu", "purple"]),
    ];

    static TOK_RE: OnceLock<Regex> = OnceLock::new();
    let tok_re = TOK_RE.get_or_init(|| Regex::new(r"[a-z0-9]+").expect("regex"));

    let mut remaining = query.to_ascii_lowercase();
    let mut groups: Vec<Vec<String>> = Vec::new();
    for &(phrase, syns) in PHRASES {
        if remaining.contains(phrase) {
            groups.push(syns.iter().map(|s| (*s).to_string()).collect());
            remaining = remaining.replace(phrase, " ");
        }
    }

    for m in tok_re.find_iter(&remaining) {
        let tok = m.as_str();
        if STOPWORDS.contains(&tok) {
            continue;
        }
        if let Some(&(_, syns)) = SYNONYMS.iter().find(|&&(k, _)| k == tok) {
            groups.push(syns.iter().map(|s| (*s).to_string()).collect());
        } else {
            groups.push(vec![tok.to_string()]);
        }
    }
    groups
}

/// Pipeline 1: 100% Deterministic File/Image Action Router (0 LLM calls).
/// Uses file extension, size, SHA-256 hash, and domain classifier only; never auto-picks when
/// confidence < 0.60, hides Face/Enhance for PDF/DOCX/TXT, shows CPU ETA per action, and logs
/// every routing decision to `audit_log.jsonl`.
pub fn route_uploaded_file_deterministically(
    path: Option<&Path>,
    audit_log_path: Option<&Path>,
) -> Value {
    let ext = path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_doc = matches!(ext.as_str(), "pdf" | "docx" | "doc" | "txt" | "md" | "rtf");
    let size_kb = path
        .and_then(|p| fs::metadata(p).ok())
        .map(|m| m.len() / 1024)
        .unwrap_or(0);
    let file_hash = path
        .and_then(|p| fs::read(p).ok())
        .map(|b| sha256_bytes(&b))
        .unwrap_or_else(|| "none".to_string());

    let (classifier, confidence, available_actions) = if is_doc {
        (
            "file_extension_document",
            0.99_f64,
            vec![
                json!({ "id": "ocr_jawi", "label": "OCR & Jawi Transcription (~30s CPU)", "eta_cpu_s": 30 }),
                json!({ "id": "summarize_doc", "label": "Summarize Document (~12s CPU)", "eta_cpu_s": 12 }),
                json!({ "id": "translate_dbp", "label": "Translate to DBP Malay (~15s CPU)", "eta_cpu_s": 15 }),
            ],
        )
    } else {
        let dom_conf = path
            .and_then(|p| crate::vision_ops::load_rgb_image(p).ok())
            .map(|img| {
                let rep = crate::conservation::classify_image_domain(&img.to_rgb8());
                if rep.is_natural_scene {
                    (
                        "domain_natural_scene",
                        (0.55 + rep.high_saturation_pct / 200.0).min(0.95),
                    )
                } else {
                    ("domain_archival_manuscript", 0.55_f64)
                }
            })
            .unwrap_or(("unknown_upload", 0.0_f64));
        (
            dom_conf.0,
            (dom_conf.1 * 100.0).round() / 100.0,
            vec![
                json!({ "id": "ocr_jawi", "label": "OCR & Jawi Transcription (~30s CPU)", "eta_cpu_s": 30 }),
                json!({ "id": "identify_face", "label": "Identify Face (~3s CPU)", "eta_cpu_s": 3 }),
                json!({ "id": "enhance_image", "label": "Enhance / Restore Image (~25s CPU)", "eta_cpu_s": 25 }),
                json!({ "id": "face_restore", "label": "Face Restore (~60s CPU)", "eta_cpu_s": 60 }),
                json!({ "id": "authenticity_check", "label": "Authenticity & Conservation (~8s CPU)", "eta_cpu_s": 8 }),
            ],
        )
    };

    let auto_picked = false; // Never auto-pick when user sent file with no prompt (confidence < 0.60 or explicit choice required)
    let chosen_action = "awaiting_user_choice";

    if let Some(log_p) = audit_log_path {
        if let Some(parent) = log_p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let entry = json!({
            "timestamp": Utc::now().to_rfc3339(),
            "event": "arkib_choose_image_action",
            "file_hash": file_hash,
            "classifier": classifier,
            "confidence": confidence,
            "chosen_action": chosen_action,
            "user_override": false,
        });
        if let Ok(line) = serde_json::to_string(&entry)
            && let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log_p)
        {
            use std::io::Write;
            let _ = writeln!(f, "{line}");
        }
    }

    json!({
        "status": "awaiting_user_choice",
        "llm_used_for_routing": false,
        "auto_picked": auto_picked,
        "file_received": path.is_some(),
        "file_type": if is_doc { "document" } else { "image" },
        "image_size_kb": size_kb,
        "file_hash": file_hash,
        "classifier": classifier,
        "confidence": confidence,
        "available_actions": available_actions,
        "display_instruction": "Reply in 1 short sentence only asking the user to pick an action below. Do NOT analyze the file or auto-run any pipeline."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches_caption(query: &str, caption: &str) -> bool {
        let groups = expand_bilingual_query_groups(query);
        let hay = caption.to_ascii_lowercase();
        !groups.is_empty()
            && groups
                .iter()
                .all(|g| g.iter().any(|syn| hay.contains(syn.as_str())))
    }

    #[test]
    fn test_bilingual_malay_english_visual_search() {
        assert!(matches_caption(
            "tunjuk gambar yang pakai cermin mata",
            "Close-up portrait of a man wearing glasses indoors"
        ));
        assert!(matches_caption(
            "pakai baju petak",
            "Smiling man in a red plaid shirt"
        ));
        assert!(matches_caption(
            "topi lanun",
            "Outdoor photo wearing a black pirate hat"
        ));
        assert!(matches_caption(
            "pakai songkok hitam",
            "Formal portrait wearing a black songkok and suit"
        ));
        assert!(matches_caption(
            "memegang mikrofon",
            "Speaker holding a microphone on stage"
        ));
        assert!(matches_caption(
            "tolong tunjuk gambar dia bersongkok hitam je",
            "Formal portrait wearing a black songkok"
        ));
        assert!(matches_caption(
            "carikan gambar yang bertudung biru",
            "Portrait of a woman wearing a blue hijab"
        ));
        assert!(matches_caption(
            "gambar berucap di pentas",
            "Speaker giving a speech on stage with a microphone"
        ));
        assert!(!matches_caption(
            "pakai cermin mata",
            "Portrait wearing a white kopiah"
        ));
    }

    #[test]
    fn test_pipeline1_choose_image_action_manuscript_and_pdf() {
        use image::{Rgb, RgbImage};
        // Manuscript photo with no prompt -> must show 5-option picker, must NOT auto-run face_restore
        let img = RgbImage::from_pixel(160, 160, Rgb([238, 228, 205]));
        let tmp_img = std::env::temp_dir().join("arkib_p1_manuscript.png");
        let tmp_log = std::env::temp_dir().join("arkib_p1_audit.jsonl");
        let _ = fs::remove_file(&tmp_log);
        img.save(&tmp_img).unwrap();

        let res = route_uploaded_file_deterministically(Some(&tmp_img), Some(&tmp_log));
        assert_eq!(res["status"], "awaiting_user_choice");
        assert_eq!(res["llm_used_for_routing"], false);
        assert_eq!(res["auto_picked"], false);
        assert_eq!(res["available_actions"].as_array().unwrap().len(), 5);
        assert!(tmp_log.is_file(), "Routing decision must be logged to audit_log.jsonl");
        let _ = fs::remove_file(&tmp_img);
        let _ = fs::remove_file(&tmp_log);

        // PDF upload -> must show ONLY OCR / Summarize / Translate (NO Face / Enhance)
        let tmp_pdf = std::env::temp_dir().join("arkib_p1_doc.pdf");
        fs::write(&tmp_pdf, b"%PDF-1.4\n").unwrap();
        let pdf_res = route_uploaded_file_deterministically(Some(&tmp_pdf), None);
        let ids: Vec<&str> = pdf_res["available_actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["ocr_jawi", "summarize_doc", "translate_dbp"]);
        let _ = fs::remove_file(&tmp_pdf);
    }
}
