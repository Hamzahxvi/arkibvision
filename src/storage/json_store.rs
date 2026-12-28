#![forbid(unsafe_code)]

//! Flat-file JSON storage backend (`metadata.json`, `arkib_vectors.json`, `guest_face_audit.jsonl`)
//! and flat-file readers used by the idempotent `--migrate-from-json` CLI.

use crate::config::AppConfig;
use crate::metadata::profile_slug;
use crate::orchestrator::{
    ChainedGuestFaceAuditRecord, GuestFaceAuditRecord, append_guest_face_audit,
    verify_audit_log_chain,
};
use crate::storage::{
    ArchiveEntityRecord, BiometricSearchHit, BiometricVectorRecord, StorageCounts, entity_id_for,
    normalize_db_visibility, normalize_vector_model_name, parse_rfc3339_or_now,
};
use crate::vector_store::{FacePoint, VectorStore};
use chrono::Utc;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct JsonStore {
    pub profile_dir: PathBuf,
    pub locations_dir: PathBuf,
    pub documents_dir: PathBuf,
    pub vectors_file: PathBuf,
    pub base_data_dir: PathBuf,
}

impl JsonStore {
    pub fn new(cfg: &AppConfig) -> Self {
        Self {
            profile_dir: cfg.profile_dir.clone(),
            locations_dir: cfg.locations_dir.clone(),
            documents_dir: cfg.documents_dir.clone(),
            vectors_file: cfg.vectors_file.clone(),
            base_data_dir: cfg.project_root.join("data"),
        }
    }

    pub fn upsert_archive_entity(&self, entity: &ArchiveEntityRecord) -> Result<(), String> {
        let (base_dir, slug) = self.resolve_entity_dir(&entity.id, &entity.category)?;
        let dir = base_dir.join(&slug);
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed creating entity dir '{}': {e}", dir.display()))?;
        let meta_path = dir.join("metadata.json");
        let pretty = serde_json::to_string_pretty(&entity.metadata)
            .map_err(|e| format!("Failed serializing metadata JSON: {e}"))?;
        let tmp = dir.join("metadata.json.tmp");
        fs::write(&tmp, pretty).map_err(|e| format!("Failed writing tmp metadata: {e}"))?;
        fs::rename(&tmp, &meta_path).map_err(|e| format!("Failed renaming metadata: {e}"))?;
        Ok(())
    }

    pub fn get_archive_entity(&self, id: &str) -> Result<Option<ArchiveEntityRecord>, String> {
        let all = self.list_archive_entities(None, false)?;
        Ok(all.into_iter().find(|e| e.id == id))
    }

    pub fn list_archive_entities(
        &self,
        category: Option<&str>,
        public_only: bool,
    ) -> Result<Vec<ArchiveEntityRecord>, String> {
        let mut out = Vec::new();
        let dirs: [(&str, &Path); 3] = [
            ("person", &self.profile_dir),
            ("location", &self.locations_dir),
            ("document", &self.documents_dir),
        ];
        for (cat, dir) in dirs {
            if let Some(filter) = category
                && !filter.eq_ignore_ascii_case(cat)
            {
                continue;
            }
            out.extend(scan_category_dir(cat, dir)?);
        }
        if public_only {
            out.retain(|e| e.visibility == "public");
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    pub fn upsert_biometric_vector(&self, record: &BiometricVectorRecord) -> Result<(), String> {
        let store = VectorStore::load_or_create_with_model(
            &self.vectors_file,
            &record.model_name,
            record.dim as usize,
        )?;
        store.upsert(FacePoint::new(
            record.id.clone(),
            record.identity_name.clone(),
            record.filename.clone(),
            record.crop_path.clone(),
            record.embedding.clone(),
        ))
    }

    pub fn search_biometric_vectors(
        &self,
        query: &[f32],
        model_name: &str,
        limit: usize,
    ) -> Result<Vec<BiometricSearchHit>, String> {
        let store =
            VectorStore::load_or_create_with_model(&self.vectors_file, model_name, query.len())?;
        Ok(store
            .search(query, limit)
            .into_iter()
            .map(|h| BiometricSearchHit {
                id: h.point.id,
                entity_id: entity_id_for("person", &profile_slug(&h.point.identity)),
                identity_name: h.point.identity,
                filename: h.point.filename,
                crop_path: h.point.crop_path,
                score: h.score,
            })
            .collect())
    }

    pub fn append_guest_face_audit(
        &self,
        rec: &GuestFaceAuditRecord,
    ) -> Result<ChainedGuestFaceAuditRecord, String> {
        append_guest_face_audit(&self.base_data_dir, rec);
        let path = self.base_data_dir.join("guest_face_audit.jsonl");
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed reading audit log after append: {e}"))?;
        let last = raw
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .ok_or_else(|| "Audit log unexpectedly empty after append".to_string())?;
        serde_json::from_str::<ChainedGuestFaceAuditRecord>(last)
            .map_err(|e| format!("Failed parsing appended audit record: {e}"))
    }

    pub fn verify_audit_chain(&self) -> Result<usize, String> {
        verify_audit_log_chain(&self.base_data_dir.join("guest_face_audit.jsonl"))
    }

    pub fn counts(&self) -> Result<StorageCounts, String> {
        let entities = self.list_archive_entities(None, false)?.len();
        let vectors = load_flat_file_vectors_from_path(&self.vectors_file)?.len();
        let (audit_recs, _) = load_flat_file_audit_records(&self.base_data_dir)?;
        Ok(StorageCounts {
            archive_entities: entities,
            biometric_vectors: vectors,
            guest_face_audit_rows: audit_recs.len(),
        })
    }

    fn resolve_entity_dir(&self, id: &str, category: &str) -> Result<(&Path, String), String> {
        let slug = id
            .split_once(':')
            .map(|(_, s)| s)
            .unwrap_or(id)
            .trim()
            .to_string();
        if slug.is_empty() || slug.contains("..") || slug.contains('/') || slug.contains('\\') {
            return Err(format!("Invalid entity slug in id '{id}'"));
        }
        let base = match category.trim().to_ascii_lowercase().as_str() {
            "person" => &self.profile_dir,
            "location" => &self.locations_dir,
            "document" => &self.documents_dir,
            other => return Err(format!("Unsupported archive entity category '{other}'")),
        };
        Ok((base.as_path(), slug))
    }
}

fn scan_category_dir(category: &str, dir: &Path) -> Result<Vec<ArchiveEntityRecord>, String> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut records = Vec::new();
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed reading directory '{}': {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let meta_path = path.join("metadata.json");
        if !meta_path.is_file() {
            continue;
        }
        let raw = match fs::read_to_string(&meta_path) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let meta: Value = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let slug = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if slug.is_empty() {
            continue;
        }
        let name = meta
            .get("identity")
            .or_else(|| meta.get("name"))
            .or_else(|| meta.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&slug)
            .to_string();
        let visibility = normalize_db_visibility(
            meta.get("guest_visibility")
                .or_else(|| meta.get("visibility"))
                .and_then(Value::as_str),
        )
        .to_string();
        let created_at = parse_rfc3339_or_now(meta.get("created_at").and_then(Value::as_str));
        let updated_at = parse_rfc3339_or_now(meta.get("updated_at").and_then(Value::as_str));
        records.push(ArchiveEntityRecord {
            id: entity_id_for(category, &slug),
            name,
            category: category.to_string(),
            visibility,
            metadata: meta,
            created_at,
            updated_at,
        });
    }
    Ok(records)
}

/// Scans all flat-file `metadata.json` records across `profiles/`, `locations/`, and `documents/`.
pub fn scan_flat_file_entities(cfg: &AppConfig) -> Result<Vec<ArchiveEntityRecord>, String> {
    JsonStore::new(cfg).list_archive_entities(None, false)
}

#[derive(serde::Deserialize)]
struct RawVectorFile {
    #[serde(default)]
    embedding_model: String,
    #[serde(default)]
    points: Vec<FacePoint>,
}

/// Reads all enrolled face vectors from `arkib_vectors.json` into normalized `BiometricVectorRecord`s.
pub fn load_flat_file_vectors(cfg: &AppConfig) -> Result<Vec<BiometricVectorRecord>, String> {
    load_flat_file_vectors_from_path(&cfg.vectors_file)
}

pub fn load_flat_file_vectors_from_path(path: &Path) -> Result<Vec<BiometricVectorRecord>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed reading vectors file '{}': {e}", path.display()))?;
    let parsed: RawVectorFile = serde_json::from_str(&raw)
        .map_err(|e| format!("Failed parsing vectors file '{}': {e}", path.display()))?;
    let now = Utc::now();
    let mut out = Vec::with_capacity(parsed.points.len());
    for pt in parsed.points {
        let dim = pt.vector.len();
        if dim != 512 && dim != 768 {
            continue;
        }
        let slug = profile_slug(&pt.identity);
        let entity_id = entity_id_for("person", &slug);
        let model_name = normalize_vector_model_name(&parsed.embedding_model, dim);
        out.push(BiometricVectorRecord {
            id: pt.id,
            entity_id,
            identity_name: pt.identity,
            model_name,
            dim: dim as i32,
            filename: pt.filename,
            crop_path: pt.crop_path,
            embedding: pt.vector,
            created_at: now,
        });
    }
    Ok(out)
}

/// Loads all records from `<base_data_dir>/guest_face_audit.jsonl` in file order.
/// Returns `(records, legacy_unchained_count)` so pre-Phase-1 unchained entries can be
/// transparently sealed into the PostgreSQL SHA-256 hash chain during migration.
pub fn load_flat_file_audit_records(
    base_data_dir: &Path,
) -> Result<(Vec<GuestFaceAuditRecord>, usize), String> {
    let path = base_data_dir.join("guest_face_audit.jsonl");
    if !path.is_file() {
        return Ok((Vec::new(), 0));
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("Failed reading audit log '{}': {e}", path.display()))?;
    let mut records = Vec::new();
    let mut legacy_count = 0usize;
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val: Value = serde_json::from_str(trimmed)
            .map_err(|e| format!("Audit JSONL line {}: invalid JSON: {e}", idx + 1))?;
        if val.get("entry_hash").is_none() || val.get("prev_hash").is_none() {
            legacy_count += 1;
        }
        let rec: GuestFaceAuditRecord = serde_json::from_value(val)
            .map_err(|e| format!("Audit JSONL line {}: invalid GuestFaceAuditRecord: {e}", idx + 1))?;
        records.push(rec);
    }
    Ok((records, legacy_count))
}
