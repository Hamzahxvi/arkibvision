#![forbid(unsafe_code)]

//! Split-Screen "Arkib Canvas" Backend API (`/canvas/api/*`).
//!
//! Serves deterministic Jawi OCR Workbench (`ocr`) and Identity Enrollment (`enroll`)
//! sessions for the LibreChat-embedded right-side drawer with zero extra LLM token cost
//! and strict Two-Tier Role Governance (Guest -> staged `REQ-*`, Admin -> direct commit).

use crate::admin::{AdminState, cors_middleware, is_admin_request};
use crate::archives;
use crate::config::AppConfig;
use crate::export::{ExportDocumentInput, build_docx_bytes, build_pdf_bytes};
use crate::jawi::decode_jawi_text;
use crate::mcp_sse::is_allowed_host;
use crate::metadata::{default_detail_visibility, profile_slug, value_to_trimmed_string};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path as AxumPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use uuid::Uuid;

const MAX_CANVAS_IMAGE_BYTES: usize = 10 * 1024 * 1024; // 10 MB

pub fn canvas_sessions_dir(cfg: &AppConfig) -> PathBuf {
    cfg.project_root
        .join("data")
        .join("interim")
        .join("canvas_sessions")
}

fn is_safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Atomically persists a Canvas session snapshot (`ocr_<id>.json` or `enroll_<id>.json`)
/// and returns its short session ID.
pub fn save_canvas_session(
    cfg: &AppConfig,
    kind: &str,
    mut payload: Map<String, Value>,
) -> Result<String, String> {
    let dir = canvas_sessions_dir(cfg);
    fs::create_dir_all(&dir).map_err(|e| format!("Create canvas_sessions dir failed: {e}"))?;
    let id = Uuid::new_v4().simple().to_string()[..12].to_string();
    payload.insert("session_id".to_string(), Value::String(id.clone()));
    payload.insert("kind".to_string(), Value::String(kind.to_string()));
    payload.insert(
        "created_at".to_string(),
        Value::String(Utc::now().to_rfc3339()),
    );
    let target = dir.join(format!("{kind}_{id}.json"));
    let tmp = dir.join(format!("{kind}_{id}.json.tmp"));
    let bytes = serde_json::to_vec_pretty(&Value::Object(payload))
        .map_err(|e| format!("Serialize canvas session failed: {e}"))?;
    fs::write(&tmp, bytes).map_err(|e| format!("Write canvas session tmp failed: {e}"))?;
    fs::rename(&tmp, &target).map_err(|e| format!("Rename canvas session failed: {e}"))?;
    Ok(id)
}

/// Removes stale Canvas session files and staged compare media older than `max_age_secs` (default 24 hours).
pub fn cleanup_stale_canvas_sessions(cfg: &AppConfig, max_age_secs: u64) -> (usize, u64) {
    let dirs = [
        canvas_sessions_dir(cfg),
        crate::compare::compare_media_dir(cfg),
    ];
    let mut removed = 0usize;
    let mut freed = 0u64;
    let now = SystemTime::now();
    for dir in dirs {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                if let Ok(meta) = fs::metadata(&p) {
                    let age = meta
                        .modified()
                        .ok()
                        .and_then(|m| now.duration_since(m).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    if age >= max_age_secs && fs::remove_file(&p).is_ok() {
                        removed += 1;
                        freed += meta.len();
                    }
                }
            }
        }
    }
    (removed, freed)
}

async fn host_guard_middleware(req: Request, next: Next) -> Response {
    if let Some(host) = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        && !is_allowed_host(host)
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "status": "error", "reason": "Forbidden Host header." })),
        )
            .into_response();
    }
    next.run(req).await
}

pub fn canvas_router(state: AdminState) -> Router {
    Router::new()
        .route("/canvas/api/session/{kind}/{id}", get(canvas_get_session))
        .route("/canvas/api/image/{id}", get(canvas_serve_image))
        .route("/canvas/api/jawi-preview", post(canvas_jawi_preview))
        .route(
            "/canvas/api/export-transcription/{format}",
            post(canvas_export_transcription),
        )
        .route("/canvas/api/submit-ocr-edit", post(canvas_submit_ocr_edit))
        .route(
            "/canvas/api/submit-enrollment",
            post(canvas_submit_enrollment),
        )
        .route(
            "/canvas/api/track-chat-query",
            post(canvas_track_chat_query),
        )
        .route(
            "/canvas/api/compare-media/{filename}",
            get(canvas_serve_compare_media),
        )
        .route("/canvas/api/compare-analyze", post(canvas_compare_analyze))
        .route(
            "/canvas/api/compare-document/{slug}",
            get(canvas_compare_document),
        )
        .route("/canvas/api/inspect-image", post(canvas_inspect_image))
        .layer(DefaultBodyLimit::max(24 * 1024 * 1024))
        .layer(middleware::from_fn(host_guard_middleware))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            cors_middleware,
        ))
        .with_state(state)
}

fn load_latest_session_of_kind(
    cfg: &AppConfig,
    kind: &str,
) -> Option<(String, Map<String, Value>)> {
    let dir = canvas_sessions_dir(cfg);
    let prefix = format!("{kind}_");
    let mut best: Option<(SystemTime, String, PathBuf)> = None;
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !fname.starts_with(&prefix) || !fname.ends_with(".json") {
                continue;
            }
            let id = fname
                .trim_start_matches(&prefix)
                .trim_end_matches(".json")
                .to_string();
            let modified = fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _, _)| modified > *t) {
                best = Some((modified, id, p));
            }
        }
    }
    let (_, id, path) = best?;
    let raw = fs::read_to_string(&path).ok()?;
    let map = serde_json::from_str::<Value>(&raw)
        .ok()?
        .as_object()
        .cloned()?;
    Some((id, map))
}

async fn canvas_get_session(
    State(state): State<AdminState>,
    headers: HeaderMap,
    AxumPath((kind, id)): AxumPath<(String, String)>,
) -> Response {
    if kind != "ocr" && kind != "enroll" && kind != "compare" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Canvas mode must be 'ocr', 'enroll', or 'compare'." })),
        )
            .into_response();
    }
    if !is_safe_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Invalid session ID." })),
        )
            .into_response();
    }

    let is_admin = is_admin_request(&headers, &state.sessions);
    let svc = state.service.clone();

    let payload = tokio::task::spawn_blocking(move || {
        let dir = canvas_sessions_dir(&svc.cfg);
        let (resolved_id, session_map) = if id == "latest" {
            load_latest_session_of_kind(&svc.cfg, &kind)
                .unwrap_or_else(|| ("new".to_string(), Map::new()))
        } else if id == "new" {
            ("new".to_string(), Map::new())
        } else {
            let path = dir.join(format!("{kind}_{id}.json"));
            let map = fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            (id.clone(), map)
        };

        if kind == "compare" {
            let docs: Vec<Value> = archives::list_documents(&svc.cfg)
                .into_iter()
                .map(|d| {
                    let slug = d.get("slug").and_then(Value::as_str).unwrap_or("").to_string();
                    let revs = crate::revisions::get_entity_revisions(&svc.cfg, "document", &slug);
                    json!({
                        "slug": slug,
                        "title": d.get("title").and_then(Value::as_str).unwrap_or(""),
                        "category": d.get("category").and_then(Value::as_str).unwrap_or(""),
                        "revision_count": revs.len(),
                    })
                })
                .collect();

            if let Some(doc_slug) = id.strip_prefix("doc_")
                && let Ok(mut cmp) = crate::compare::build_archived_document_comparison(&svc.cfg, doc_slug)
            {
                if let Some(obj) = cmp.as_object_mut() {
                    obj.insert("status".into(), json!("ok"));
                    obj.insert("kind".into(), json!("compare"));
                    obj.insert("session_id".into(), json!(id));
                    obj.insert("is_admin".into(), json!(is_admin));
                    obj.insert("documents".into(), json!(docs));
                }
                return cmp;
            }

            let mut out = session_map;
            out.insert("status".into(), json!("ok"));
            out.insert("kind".into(), json!("compare"));
            out.insert("session_id".into(), json!(resolved_id));
            out.insert("is_admin".into(), json!(is_admin));
            out.insert("documents".into(), json!(docs));
            Value::Object(out)
        } else if kind == "ocr" {
            let raw_jawi = crate::jawi::strip_arabic_harakat(
                session_map
                    .get("raw_jawi_text")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            );
            let decoded = if !raw_jawi.trim().is_empty() {
                decode_jawi_text(raw_jawi.clone()).unwrap_or_else(|_| json!({}))
            } else {
                json!({
                    "corrected_jawi_lines": [],
                    "standard_malay_rumi_lines": [],
                    "standard_malay_rumi_text": "",
                    "coverage_pct": 100.0,
                    "script_style": "modern_jawi",
                    "hijri_colophon_dates": [],
                })
            };
            let has_image = session_map
                .get("source_image_path")
                .and_then(Value::as_str)
                .is_some_and(|p| Path::new(p).is_file());
            let image_url = if has_image && resolved_id != "new" {
                Value::String(format!("/canvas/api/image/ocr_{resolved_id}"))
            } else {
                Value::Null
            };
            // Public document list (slug + title only) so admin/guest can link an edit to a document.
            let docs: Vec<Value> = archives::list_documents(&svc.cfg)
                .into_iter()
                .map(|d| {
                    json!({
                        "slug": d.get("slug").and_then(Value::as_str).unwrap_or(""),
                        "title": d.get("title").and_then(Value::as_str).unwrap_or(""),
                        "reference_code": d.get("reference_code").and_then(Value::as_str).unwrap_or(""),
                    })
                })
                .collect();

            json!({
                "status": "ok",
                "kind": "ocr",
                "session_id": resolved_id,
                "is_admin": is_admin,
                "file": session_map.get("file").cloned().unwrap_or_else(|| json!("")),
                "document_slug": session_map.get("document_slug").cloned().unwrap_or(Value::Null),
                "image_url": image_url,
                "image_dimensions": session_map.get("image_dimensions").cloned().unwrap_or(Value::Null),
                "has_rubrication": session_map.get("has_rubrication").and_then(Value::as_bool).unwrap_or(false),
                "chunks": session_map.get("chunks").cloned().unwrap_or_else(|| json!([])),
                "raw_jawi_text": raw_jawi,
                "corrected_jawi_lines": decoded["corrected_jawi_lines"],
                "standard_malay_rumi_lines": decoded["standard_malay_rumi_lines"],
                "standard_malay_rumi_text": decoded["standard_malay_rumi_text"],
                "coverage_pct": decoded["coverage_pct"],
                "script_style": decoded["script_style"],
                "hijri_colophon_dates": decoded["hijri_colophon_dates"],
                "documents": docs,
            })
        } else {
            // Enroll mode: return ONLY public display names, group folders, and field schema hints (NEVER private values!).
            let has_image = session_map
                .get("source_image_path")
                .and_then(Value::as_str)
                .is_some_and(|p| Path::new(p).is_file());
            let image_url = if has_image && resolved_id != "new" {
                Value::String(format!("/canvas/api/image/enroll_{resolved_id}"))
            } else {
                Value::Null
            };
            let existing_identities: Vec<String> = svc.store.list_counts().into_keys().collect();
            let people_groups: Vec<Value> = archives::list_people_groups(&svc.cfg)
                .into_iter()
                .map(|g| {
                    json!({
                        "slug": g.get("slug").and_then(Value::as_str).unwrap_or(""),
                        "name": g.get("name").and_then(Value::as_str).unwrap_or(""),
                    })
                })
                .collect();

            json!({
                "status": "ok",
                "kind": "enroll",
                "session_id": resolved_id,
                "is_admin": is_admin,
                "file": session_map.get("file").cloned().unwrap_or_else(|| json!("")),
                "image_url": image_url,
                "image_dimensions": session_map.get("image_dimensions").cloned().unwrap_or(Value::Null),
                "face_box_xywh": session_map.get("face_box_xywh").cloned().unwrap_or(Value::Null),
                "matched_identities": session_map.get("matched_identities").cloned().unwrap_or_else(|| json!([])),
                "suggested_identity": session_map.get("suggested_identity").cloned().unwrap_or_else(|| json!("")),
                "existing_identities": existing_identities,
                "people_groups": people_groups,
                "public_field_hints": ["description", "location", "photograph_by", "date", "notes", "role", "department"],
                "private_field_hints": ["no_kp", "phone", "email", "dob", "address", "passport"],
            })
        }
    })
    .await
    .unwrap_or_else(|e| json!({ "status": "error", "reason": e.to_string() }));

    (StatusCode::OK, Json(payload)).into_response()
}

async fn canvas_serve_image(
    State(state): State<AdminState>,
    AxumPath(session_key): AxumPath<String>,
) -> Response {
    if !is_safe_id(&session_key) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let session_file = canvas_sessions_dir(&state.service.cfg).join(format!("{session_key}.json"));
    let Ok(raw) = fs::read_to_string(&session_file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(img_path_str) = val.get("source_image_path").and_then(Value::as_str) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let img_path = PathBuf::from(img_path_str);
    if !img_path.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Enforce canonical path boundary (must reside inside project_root or librechat_dir).
    let Ok(canon) = img_path.canonicalize() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let allowed_roots = [
        state.service.cfg.project_root.canonicalize().ok(),
        state.service.cfg.librechat_dir.canonicalize().ok(),
    ];
    let within_allowed = allowed_roots
        .iter()
        .flatten()
        .any(|root| canon.starts_with(root));
    if !within_allowed {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(bytes) = fs::read(&canon) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = mime_guess::from_path(&canon).first_or_octet_stream();
    let mut resp = Response::new(Body::from(bytes));
    if let Ok(hv) = HeaderValue::from_str(mime.as_ref()) {
        resp.headers_mut().insert(header::CONTENT_TYPE, hv);
    }
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=60"),
    );
    resp
}

#[derive(Deserialize)]
struct JawiPreviewReq {
    jawi_text: String,
}

async fn canvas_jawi_preview(Json(payload): Json<JawiPreviewReq>) -> Response {
    match decode_jawi_text(payload.jawi_text) {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(reason) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": reason })),
        )
            .into_response(),
    }
}

#[derive(Clone, Debug, Deserialize, serde::Serialize)]
pub struct LexiconPair {
    pub jawi: String,
    pub rumi: String,
}

#[derive(Deserialize)]
struct SubmitOcrEditReq {
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    document_slug: Option<String>,
    #[serde(default)]
    document_title: Option<String>,
    #[serde(default)]
    edited_jawi_text: String,
    #[serde(default)]
    edited_rumi_text: String,
    #[serde(default)]
    raw_ocr_text: Option<String>,
    #[serde(default)]
    verified: Option<bool>,
    #[serde(default)]
    change_summary: Option<String>,
    #[serde(default)]
    include_uploaded_image: Option<bool>,
    #[serde(default)]
    include_refined_image: Option<bool>,
    #[serde(default)]
    include_raw_ocr: Option<bool>,
    #[serde(default)]
    include_jawi: Option<bool>,
    #[serde(default)]
    include_rumi: Option<bool>,
    #[serde(default)]
    include_lexicon: Option<bool>,
    #[serde(default)]
    lexicon_suggestions: Vec<LexiconPair>,
    #[serde(default)]
    notes: Option<String>,
}

/// Deduplicated, atomic append of verified Jawi–Rumi word pairs to `data/lexicon/dbp_jawi_rumi.tsv`.
pub fn append_verified_lexicon_pairs(
    cfg: &AppConfig,
    pairs: &[LexiconPair],
) -> Result<usize, String> {
    let clean_pairs: Vec<(String, String)> = pairs
        .iter()
        .filter_map(|p| {
            let j = p.jawi.trim().replace(['\t', '\r', '\n'], "");
            let r = p.rumi.trim().replace(['\t', '\r', '\n'], "");
            if j.is_empty() || r.is_empty() {
                None
            } else {
                Some((j, r))
            }
        })
        .collect();
    if clean_pairs.is_empty() {
        return Ok(0);
    }

    let lexicon_path = cfg
        .project_root
        .join("data")
        .join("lexicon")
        .join("dbp_jawi_rumi.tsv");
    if let Some(parent) = lexicon_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Create lexicon dir failed: {e}"))?;
    }

    let existing_raw = fs::read_to_string(&lexicon_path).unwrap_or_default();
    let mut seen_keys: HashSet<String> = HashSet::new();
    for line in existing_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((first, _)) = trimmed.split_once('\t') {
            seen_keys.insert(crate::jawi::normalize_jawi_key(first.trim()));
        }
    }

    let mut additions = Vec::new();
    for (j, r) in clean_pairs {
        let key = crate::jawi::normalize_jawi_key(&j);
        if !key.is_empty() && seen_keys.insert(key) {
            additions.push(format!("{j}\t{j}\t{r}"));
        }
    }
    if additions.is_empty() {
        return Ok(0);
    }

    let mut updated = existing_raw;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    for row in &additions {
        updated.push_str(row);
        updated.push('\n');
    }

    let tmp = lexicon_path.with_extension("tsv.tmp");
    fs::write(&tmp, updated.as_bytes()).map_err(|e| format!("Write lexicon tmp failed: {e}"))?;
    fs::rename(&tmp, &lexicon_path).map_err(|e| format!("Rename lexicon failed: {e}"))?;
    Ok(additions.len())
}

/// Applies an approved/direct OCR edit atomically to `data/processed/documents/<slug>/metadata.json`
/// (creating a verified archival document if `document_slug` is omitted) and optionally appends
/// verified lexicon pairs to `data/lexicon/dbp_jawi_rumi.tsv`.
#[allow(clippy::too_many_arguments)]
pub fn apply_ocr_edit_to_archive(
    cfg: &AppConfig,
    document_slug: Option<&str>,
    document_title: Option<&str>,
    edited_jawi: &str,
    edited_rumi: &str,
    notes: &str,
    lexicon_suggestions: &[LexiconPair],
    add_to_lexicon: bool,
) -> Result<Value, String> {
    let target_slug = document_slug
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            let base_title = document_title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Verified Jawi Transcription");
            let s = profile_slug(base_title);
            if s.is_empty() {
                format!("jawi_{}", &Uuid::new_v4().simple().to_string()[..8])
            } else {
                s
            }
        });

    let doc_dir = cfg.documents_dir.join(&target_slug);
    fs::create_dir_all(doc_dir.join("files"))
        .map_err(|e| format!("Create document dir failed: {e}"))?;
    let meta_path = doc_dir.join("metadata.json");
    let before_meta: Map<String, Value> = fs::read_to_string(&meta_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let had_existing = !before_meta.is_empty();
    let mut meta = before_meta.clone();

    meta.entry("slug".to_string())
        .or_insert_with(|| Value::String(target_slug.clone()));
    if meta
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .is_empty()
    {
        let title = document_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Verified Jawi Transcription");
        meta.insert("title".to_string(), Value::String(title.to_string()));
    }
    meta.insert("script_type".to_string(), Value::String("jawi".to_string()));
    meta.insert(
        "jawi_text".to_string(),
        Value::String(edited_jawi.to_string()),
    );
    let combined_text = if edited_rumi.trim().is_empty() {
        edited_jawi.to_string()
    } else {
        edited_rumi.to_string()
    };
    meta.insert(
        "extracted_text".to_string(),
        Value::String(combined_text.clone()),
    );
    meta.insert("verified_by_human".to_string(), Value::Bool(true));
    if !notes.trim().is_empty() {
        meta.insert("notes".to_string(), Value::String(notes.trim().to_string()));
    }
    let structured = archives::extract_document_structure(&combined_text);
    if let Some(h) = structured.get("hijri_date").and_then(Value::as_str)
        && !h.is_empty()
    {
        meta.insert("hijri_date".to_string(), Value::String(h.to_string()));
    }
    if let Some(g) = structured
        .get("gregorian_date_masihi")
        .and_then(Value::as_str)
        && !g.is_empty()
    {
        meta.insert(
            "gregorian_date_masihi".to_string(),
            Value::String(g.to_string()),
        );
    }
    meta.insert(
        "updated_at".to_string(),
        Value::String(Utc::now().to_rfc3339()),
    );
    meta.entry("created_at".to_string())
        .or_insert_with(|| Value::String(Utc::now().to_rfc3339()));

    let pretty = serde_json::to_string_pretty(&Value::Object(meta.clone()))
        .map_err(|e| format!("Serialize document.json failed: {e}"))?;
    let tmp = meta_path.with_extension("json.tmp");
    fs::write(&tmp, pretty).map_err(|e| format!("Write document tmp failed: {e}"))?;
    fs::rename(&tmp, &meta_path).map_err(|e| format!("Rename document failed: {e}"))?;

    let title_str = meta
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(&target_slug);
    if had_existing {
        let _ = crate::revisions::record_metadata_change(
            cfg,
            "document",
            &target_slug,
            title_str,
            &cfg.admin_user,
            "canvas_ocr_edit",
            &before_meta,
            &meta,
        );
    } else {
        let _ = crate::revisions::record_lifecycle_event(
            cfg,
            "document",
            &target_slug,
            title_str,
            &cfg.admin_user,
            "created",
            None,
            Some(&meta),
        );
    }

    // Automatically write a downloadable .docx file into the document folder so it is immediately usable (never 0 files).
    let export_in = ExportDocumentInput::from_doc_value(&Value::Object(meta));
    if let Ok(docx_bytes) = build_docx_bytes(&export_in) {
        let docx_path = doc_dir.join("files").join(format!("{target_slug}.docx"));
        let docx_tmp = docx_path.with_extension("docx.tmp");
        if fs::write(&docx_tmp, docx_bytes).is_ok() {
            let _ = fs::rename(&docx_tmp, &docx_path);
        }
    }

    let lexicon_added = if add_to_lexicon {
        append_verified_lexicon_pairs(cfg, lexicon_suggestions)?
    } else {
        0
    };

    Ok(json!({
        "status": "saved_by_admin",
        "document_slug": target_slug,
        "verified_by_human": true,
        "lexicon_added": lexicon_added,
    }))
}

#[derive(Deserialize)]
struct ExportTranscriptionReq {
    #[serde(default)]
    title: String,
    #[serde(default)]
    jawi_text: String,
    #[serde(default)]
    rumi_text: String,
    #[serde(default)]
    notes: String,
}

async fn canvas_export_transcription(
    AxumPath(format): AxumPath<String>,
    Json(payload): Json<ExportTranscriptionReq>,
) -> Response {
    let fmt = format.trim().to_ascii_lowercase();
    if fmt != "docx" && fmt != "pdf" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Format must be 'docx' or 'pdf'." })),
        )
            .into_response();
    }
    let title = if payload.title.trim().is_empty() {
        "Jawi Archival Transcription".to_string()
    } else {
        payload.title.trim().to_string()
    };
    let structured = archives::extract_document_structure(if payload.rumi_text.trim().is_empty() {
        &payload.jawi_text
    } else {
        &payload.rumi_text
    });
    let doc_input = ExportDocumentInput {
        title: title.clone(),
        reference_code: String::new(),
        group: String::new(),
        script_type: "jawi".to_string(),
        verified_by_human: false,
        hijri_date: structured["hijri_date"].as_str().unwrap_or("").to_string(),
        gregorian_date_masihi: structured["gregorian_date_masihi"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        jawi_text: payload.jawi_text,
        rumi_text: payload.rumi_text,
        summary: String::new(),
        notes: payload.notes,
    };
    let slug = {
        let s = profile_slug(&title);
        if s.is_empty() {
            "jawi_transcription".to_string()
        } else {
            s
        }
    };
    let built = if fmt == "docx" {
        build_docx_bytes(&doc_input).map(|b| {
            (
                b,
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                format!("{slug}.docx"),
            )
        })
    } else {
        build_pdf_bytes(&doc_input).map(|b| (b, "application/pdf", format!("{slug}.pdf")))
    };
    match built {
        Ok((bytes, mime, fname)) => {
            let mut resp = Response::new(Body::from(bytes));
            if let Ok(hv) = HeaderValue::from_str(mime) {
                resp.headers_mut().insert(header::CONTENT_TYPE, hv);
            }
            if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{fname}\"")) {
                resp.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
            }
            resp
        }
        Err(reason) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "status": "error", "reason": reason })),
        )
            .into_response(),
    }
}

async fn canvas_submit_ocr_edit(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(payload): Json<SubmitOcrEditReq>,
) -> Response {
    if payload.edited_jawi_text.trim().is_empty() && payload.edited_rumi_text.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "status": "error",
                "reason": "Provide edited Jawi or Rumi text before submitting.",
            })),
        )
            .into_response();
    }

    let is_admin = is_admin_request(&headers, &state.sessions);
    let svc = state.service.clone();

    let (code, body) = tokio::task::spawn_blocking(move || {
        let notes = payload.notes.unwrap_or_default();
        let inc_jawi = payload.include_jawi.unwrap_or(true);
        let inc_rumi = payload.include_rumi.unwrap_or(true);
        let inc_lex = payload.include_lexicon.unwrap_or(true);
        let inc_orig_img = payload.include_uploaded_image.unwrap_or(false);
        let inc_ref_img = payload.include_refined_image.unwrap_or(false);
        let inc_raw_ocr = payload.include_raw_ocr.unwrap_or(false);
        let is_verified = payload.verified.unwrap_or(true);
        let save_jawi = if inc_jawi {
            payload.edited_jawi_text.as_str()
        } else {
            ""
        };
        let save_rumi = if inc_rumi {
            payload.edited_rumi_text.as_str()
        } else {
            ""
        };
        if is_admin {
            match apply_ocr_edit_to_archive(
                &svc.cfg,
                payload.document_slug.as_deref(),
                payload.document_title.as_deref(),
                save_jawi,
                save_rumi,
                &notes,
                &payload.lexicon_suggestions,
                inc_lex,
            ) {
                Ok(mut val) => {
                    let mut saved_items: Vec<String> = Vec::new();
                    if inc_jawi && !save_jawi.trim().is_empty() {
                        saved_items.push("Teks Jawi".to_string());
                    }
                    if inc_rumi && !save_rumi.trim().is_empty() {
                        saved_items.push("Transkripsi Rumi DBP".to_string());
                    }
                    if let Some(slug) = val.get("document_slug").and_then(Value::as_str).map(String::from) {
                        let doc_dir = svc.cfg.documents_dir.join(&slug);
                        let files_dir = doc_dir.join("files");
                        let _ = fs::create_dir_all(&files_dir);
                        let meta_path = doc_dir.join("metadata.json");
                        let mut meta: Map<String, Value> = fs::read_to_string(&meta_path)
                            .ok()
                            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                            .and_then(|v| v.as_object().cloned())
                            .unwrap_or_default();

                        meta.insert("verified_by_human".to_string(), Value::Bool(is_verified));
                        meta.insert(
                            "verification_status".to_string(),
                            Value::String(if is_verified { "VERIFIED" } else { "DRAFT" }.to_string()),
                        );
                        if let Some(ref csum) = payload.change_summary
                            && !csum.trim().is_empty()
                        {
                            meta.insert("edit_change_summary".to_string(), Value::String(csum.trim().to_string()));
                        }

                        let mut doc_files: Vec<Value> = meta
                            .get("files")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let mut register_file = |fname: &str, label: &str| {
                            let exists = doc_files
                                .iter()
                                .any(|f| f.get("filename").and_then(Value::as_str) == Some(fname));
                            if !exists {
                                doc_files.push(json!({
                                    "filename": fname,
                                    "label": label,
                                    "saved_at": Utc::now().to_rfc3339(),
                                }));
                            }
                        };

                        if inc_jawi && !save_jawi.trim().is_empty()
                            && fs::write(files_dir.join("verified_jawi.txt"), save_jawi).is_ok()
                        {
                            register_file("verified_jawi.txt", "Verified Jawi Text");
                        }
                        if inc_rumi && !save_rumi.trim().is_empty()
                            && fs::write(files_dir.join("verified_rumi_dbp.txt"), save_rumi).is_ok()
                        {
                            register_file("verified_rumi_dbp.txt", "Verified Rumi (DBP) Transcription");
                        }
                        if inc_raw_ocr
                            && let Some(ref raw_ocr) = payload.raw_ocr_text
                            && !raw_ocr.trim().is_empty()
                        {
                            meta.insert("raw_ocr_text".to_string(), Value::String(raw_ocr.clone()));
                            if fs::write(files_dir.join("raw_ocr_output.txt"), raw_ocr).is_ok() {
                                register_file("raw_ocr_output.txt", "Raw OCR Output");
                                saved_items.push("Output OCR Asal".to_string());
                            }
                        }

                        // Resolve uploaded manuscript source image from session (or latest OCR session / upload)
                        if inc_orig_img || inc_ref_img {
                            let session_img: Option<PathBuf> = {
                                let sid = payload.session_id.trim();
                                let from_sid = if !sid.is_empty() && sid != "new" && is_safe_id(sid) {
                                    let sp = canvas_sessions_dir(&svc.cfg).join(format!("ocr_{sid}.json"));
                                    fs::read_to_string(&sp)
                                        .ok()
                                        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                                        .and_then(|v| v.get("source_image_path").and_then(Value::as_str).map(PathBuf::from))
                                        .filter(|p| p.is_file())
                                } else {
                                    None
                                };
                                from_sid
                                    .or_else(|| {
                                        load_latest_session_of_kind(&svc.cfg, "ocr")
                                            .and_then(|(_, m)| {
                                                m.get("source_image_path")
                                                    .and_then(Value::as_str)
                                                    .map(PathBuf::from)
                                            })
                                            .filter(|p| p.is_file())
                                    })
                                    .or_else(|| svc.resolve_image_path("").ok())
                            };

                            if let Some(src_img) = session_img {
                                if inc_orig_img {
                                    let ext = src_img
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .unwrap_or("jpg");
                                    let out_name = format!("uploaded_original.{ext}");
                                    if fs::copy(&src_img, files_dir.join(&out_name)).is_ok() {
                                        register_file(&out_name, "Uploaded Original Image");
                                        saved_items.push("Gambar Asal".to_string());
                                    }
                                }
                                if inc_ref_img {
                                    if let Ok(enh) = crate::conservation::enhance_archival_image(
                                        &svc.cfg,
                                        &src_img,
                                        "jawi_ink_contrast",
                                    ) && let Some(efname) = enh.get("enhanced_filename").and_then(Value::as_str)
                                    {
                                        let epath = svc
                                            .cfg
                                            .project_root
                                            .join("data")
                                            .join("processed")
                                            .join("enhanced")
                                            .join(efname);
                                        if epath.is_file()
                                            && fs::copy(&epath, files_dir.join("refined_manuscript.jpg")).is_ok()
                                        {
                                            register_file("refined_manuscript.jpg", "Refined Archival Image (Ink Enhanced)");
                                            saved_items.push("Gambar Dipulih".to_string());
                                        }
                                    }
                                }
                            }
                        }

                        if !doc_files.is_empty() {
                            meta.insert("files".to_string(), Value::Array(doc_files));
                        }
                        if let Ok(pretty) = serde_json::to_string_pretty(&Value::Object(meta)) {
                            let tmp = meta_path.with_extension("json.tmp");
                            if fs::write(&tmp, pretty).is_ok() {
                                let _ = fs::rename(&tmp, &meta_path);
                            }
                        }
                    }
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("saved_items".to_string(), json!(saved_items));
                        obj.insert("verified".to_string(), Value::Bool(is_verified));
                    }
                    (StatusCode::OK, val)
                }
                Err(reason) => (
                    StatusCode::BAD_REQUEST,
                    json!({ "status": "error", "reason": reason }),
                ),
            }
        } else {
            let res = svc.stage_ocr_correction_request(
                &payload.session_id,
                payload.document_slug.as_deref(),
                payload.document_title.as_deref(),
                &payload.edited_jawi_text,
                &payload.edited_rumi_text,
                &payload.lexicon_suggestions,
                &notes,
            );
            (StatusCode::OK, res)
        }
    })
    .await
    .unwrap_or_else(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "status": "error", "reason": e.to_string() }),
        )
    });

    (code, Json(body)).into_response()
}

#[derive(Deserialize)]
struct SubmitEnrollmentReq {
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    image_base64: String,
    #[serde(default)]
    identity_name: String,
    #[serde(default)]
    existing_identity: Option<String>,
    #[serde(default)]
    group_folder: String,
    #[serde(default)]
    public_fields: Map<String, Value>,
    #[serde(default)]
    private_fields: Map<String, Value>,
    #[serde(default)]
    notes: String,
}

/// Classifies submitted Canvas enrollment fields using `src/metadata.rs::default_detail_visibility`
/// so sensitive keys (`ic`, `nric`, `no_kp`, `phone`, `email`, `dob`, `passport`, etc.) are
/// ALWAYS routed into private storage even if submitted inside `public_fields`.
pub fn build_classified_proposed_metadata(
    cfg: &AppConfig,
    group_folder: &str,
    public_fields: &Map<String, Value>,
    private_fields: &Map<String, Value>,
    notes: &str,
) -> Map<String, Value> {
    let mut proposed = Map::new();
    let mut other_details = Map::new();

    if !group_folder.trim().is_empty() {
        if let Some((gs, gn)) = archives::resolve_people_group(cfg, group_folder) {
            proposed.insert("group_slug".to_string(), Value::String(gs));
            proposed.insert("group".to_string(), Value::String(gn));
        } else {
            proposed.insert(
                "group".to_string(),
                Value::String(group_folder.trim().to_string()),
            );
        }
    }

    let standard_public = ["description", "location", "photograph_by", "date", "time"];

    for (raw_k, raw_v) in public_fields {
        let k = raw_k.trim();
        let v = value_to_trimmed_string(raw_v);
        if k.is_empty() || v.is_empty() {
            continue;
        }
        // Enforce metadata.rs privacy boundary: sensitive keys can NEVER remain public!
        if default_detail_visibility(k) == "private" {
            other_details.insert(
                k.to_string(),
                json!({ "value": v, "visibility": "private" }),
            );
        } else if standard_public.contains(&k.to_ascii_lowercase().as_str()) {
            proposed.insert(k.to_ascii_lowercase(), Value::String(v));
        } else {
            other_details.insert(k.to_string(), json!({ "value": v, "visibility": "public" }));
        }
    }

    for (raw_k, raw_v) in private_fields {
        let k = raw_k.trim();
        let v = value_to_trimmed_string(raw_v);
        if k.is_empty() || v.is_empty() {
            continue;
        }
        other_details.insert(
            k.to_string(),
            json!({ "value": v, "visibility": "private" }),
        );
    }

    if !notes.trim().is_empty() {
        proposed.insert("notes".to_string(), Value::String(notes.trim().to_string()));
    }
    if !other_details.is_empty() {
        proposed.insert("other_details".to_string(), Value::Object(other_details));
    }
    proposed
}

fn decode_canvas_image_base64(raw: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Missing image data (`image_base64`).".to_string());
    }
    let b64_part = match trimmed.split_once(",") {
        Some((prefix, rest)) if prefix.starts_with("data:image/") => rest.trim(),
        _ => trimmed,
    };
    // Pre-check base64 length (~4/3 expansion) before allocating full decoded buffer.
    if b64_part.len() > (MAX_CANVAS_IMAGE_BYTES * 4) / 3 + 64 {
        return Err("Image exceeds maximum allowed size of 10 MB.".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64_part)
        .map_err(|e| format!("Invalid base64 image payload: {e}"))?;
    if bytes.is_empty() || bytes.len() > MAX_CANVAS_IMAGE_BYTES {
        return Err("Decoded image is empty or exceeds 10 MB.".to_string());
    }
    // Validate image bytes decode cleanly via safe Rust `image` crate.
    image::load_from_memory(&bytes)
        .map_err(|e| format!("Uploaded image could not be decoded as a valid image: {e}"))?;
    Ok(bytes)
}

async fn canvas_submit_enrollment(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(payload): Json<SubmitEnrollmentReq>,
) -> Response {
    let target_name = payload
        .existing_identity
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| payload.identity_name.trim())
        .to_string();
    if target_name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Person name is required." })),
        )
            .into_response();
    }

    let is_admin = is_admin_request(&headers, &state.sessions);
    let svc = state.service.clone();

    let (code, body) = tokio::task::spawn_blocking(move || {
        // Resolve image bytes either from base64 canvas crop or fallback to the session's source image.
        let image_bytes = if !payload.image_base64.trim().is_empty() {
            match decode_canvas_image_base64(&payload.image_base64) {
                Ok(b) => b,
                Err(reason) => {
                    return (
                        StatusCode::BAD_REQUEST,
                        json!({ "status": "error", "reason": reason }),
                    );
                }
            }
        } else if is_safe_id(&payload.session_id) {
            let sfile =
                canvas_sessions_dir(&svc.cfg).join(format!("enroll_{}.json", payload.session_id));
            let resolved = fs::read_to_string(&sfile)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| {
                    v.get("source_image_path")
                        .and_then(Value::as_str)
                        .map(PathBuf::from)
                });
            match resolved.and_then(|p| fs::read(&p).ok()) {
                Some(b) if !b.is_empty() && b.len() <= MAX_CANVAS_IMAGE_BYTES => b,
                _ => {
                    return (
                        StatusCode::BAD_REQUEST,
                        json!({
                            "status": "error",
                            "reason": "Provide a cropped/uploaded image before submitting enrollment.",
                        }),
                    );
                }
            }
        } else {
            return (
                StatusCode::BAD_REQUEST,
                json!({
                    "status": "error",
                    "reason": "Provide a cropped/uploaded image before submitting enrollment.",
                }),
            );
        };

        let proposed = build_classified_proposed_metadata(
            &svc.cfg,
            &payload.group_folder,
            &payload.public_fields,
            &payload.private_fields,
            &payload.notes,
        );

        let staged_dir = svc.cfg.pending_dir.join("staged");
        let _ = fs::create_dir_all(&staged_dir);
        let temp_file = staged_dir.join(format!("CANVAS-{}.jpg", Uuid::new_v4().simple()));
        if let Err(e) = fs::write(&temp_file, &image_bytes) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "status": "error", "reason": format!("Failed saving image: {e}") }),
            );
        }

        if is_admin {
            let existing_target = payload
                .existing_identity
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let enroll_res = if let Some(existing_name) = existing_target {
                svc.admin_add_profile_image(existing_name, &temp_file)
            } else {
                let proposed_str =
                    serde_json::to_string(&Value::Object(proposed.clone())).unwrap_or_default();
                svc.tool_enroll_named_identity(
                    &target_name,
                    &temp_file.to_string_lossy(),
                    &svc.cfg.admin_key,
                    &proposed_str,
                )
            };
            let _ = fs::remove_file(&temp_file);
            let st = enroll_res
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("");
            if st != "enrolled_by_admin" && st != "image_added" && st != "unchanged" {
                return (StatusCode::BAD_REQUEST, enroll_res);
            }
            if !proposed.is_empty() {
                let proposed_str =
                    serde_json::to_string(&Value::Object(proposed)).unwrap_or_default();
                let _ = svc.tool_request_update_metadata(
                    &target_name,
                    &proposed_str,
                    &payload.notes,
                    &svc.cfg.admin_key,
                );
            }
            let mut out = enroll_res.as_object().cloned().unwrap_or_default();
            out.insert("is_admin".to_string(), Value::Bool(true));
            out.insert("identity".to_string(), Value::String(target_name));
            (StatusCode::OK, Value::Object(out))
        } else {
            // Guest path: stage strictly into pending_requests (NEVER touches arkib_vectors.json or profiles/).
            let staged_res = svc.stage_canvas_enrollment_request(
                &target_name,
                &temp_file,
                proposed,
                &payload.notes,
            );
            let _ = fs::remove_file(&temp_file);
            (StatusCode::OK, staged_res)
        }
    })
    .await
    .unwrap_or_else(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({ "status": "error", "reason": e.to_string() }),
        )
    });

    (code, Json(body)).into_response()
}

#[derive(Deserialize)]
struct TrackChatQueryReq {
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    actor: String,
}

async fn canvas_track_chat_query(
    State(state): State<AdminState>,
    headers: HeaderMap,
    Json(payload): Json<TrackChatQueryReq>,
) -> Json<Value> {
    let prompt = payload.prompt.trim().to_string();
    if prompt.len() >= 2 {
        let actor = if !payload.actor.trim().is_empty() {
            payload.actor.trim().to_string()
        } else if is_admin_request(&headers, &state.sessions) {
            state.service.cfg.admin_user.clone()
        } else {
            "chatbot_user".to_string()
        };
        let cfg = state.service.cfg.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::analytics::record_chat_prompt(&cfg, &prompt, &actor);
        })
        .await;
    }
    Json(json!({ "status": "ok" }))
}

async fn canvas_serve_compare_media(
    State(state): State<AdminState>,
    AxumPath(filename): AxumPath<String>,
) -> Response {
    let clean = filename.trim();
    if clean.is_empty()
        || clean.contains("..")
        || clean.contains('/')
        || clean.contains('\\')
        || clean.contains('\0')
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let path = crate::compare::compare_media_dir(&state.service.cfg).join(clean);
    let Ok(bytes) = fs::read(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = mime_guess::from_path(&path)
        .first_or_octet_stream()
        .essence_str()
        .to_string();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn canvas_compare_analyze(
    State(state): State<AdminState>,
    mut multipart: Multipart,
) -> Response {
    let mut before_name = String::new();
    let mut before_bytes: Option<Vec<u8>> = None;
    let mut after_name = String::new();
    let mut after_bytes: Option<Vec<u8>> = None;
    let mut title = String::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        match field.name() {
            Some("before_file") | Some("before") => {
                before_name = field.file_name().unwrap_or("before.bin").to_string();
                if let Ok(b) = field.bytes().await {
                    before_bytes = Some(b.to_vec());
                }
            }
            Some("after_file") | Some("after") => {
                after_name = field.file_name().unwrap_or("after.bin").to_string();
                if let Ok(b) = field.bytes().await {
                    after_bytes = Some(b.to_vec());
                }
            }
            Some("title") => {
                if let Ok(t) = field.text().await {
                    title = t.trim().to_string();
                }
            }
            _ => {}
        }
    }

    let (Some(b_bytes), Some(a_bytes)) = (before_bytes, after_bytes) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Select both a Before file and an After file to compare." })),
        )
            .into_response();
    };
    if b_bytes.len() > MAX_CANVAS_IMAGE_BYTES || a_bytes.len() > MAX_CANVAS_IMAGE_BYTES {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Each file must be 10 MB or smaller." })),
        )
            .into_response();
    }
    if title.is_empty() {
        title = format!("{before_name} → {after_name}");
    }

    let cfg = state.service.cfg.clone();
    match tokio::task::spawn_blocking(move || {
        crate::compare::build_file_comparison_session(
            &cfg,
            &title,
            &before_name,
            &b_bytes,
            &after_name,
            &a_bytes,
        )
    })
    .await
    {
        Ok(Ok((_sid, mut out))) => {
            if let Some(o) = out.as_object_mut() {
                o.insert("status".into(), json!("ok"));
                o.insert("kind".into(), json!("compare"));
            }
            (StatusCode::OK, Json(out)).into_response()
        }
        Ok(Err(reason)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": reason })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "status": "error", "reason": e.to_string() })),
        )
            .into_response(),
    }
}

async fn canvas_compare_document(
    State(state): State<AdminState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    if !is_safe_id(&slug) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Invalid document slug." })),
        )
            .into_response();
    }
    let cfg = state.service.cfg.clone();
    match tokio::task::spawn_blocking(move || {
        crate::compare::build_archived_document_comparison(&cfg, &slug)
    })
    .await
    {
        Ok(Ok(mut out)) => {
            if let Some(o) = out.as_object_mut() {
                o.insert("status".into(), json!("ok"));
                o.insert("kind".into(), json!("compare"));
            }
            (StatusCode::OK, Json(out)).into_response()
        }
        Ok(Err(reason)) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "status": "error", "reason": reason })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "status": "error", "reason": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct InspectImagePayload {
    #[serde(default)]
    image_data_url: String,
}

/// Fast context-aware image inspection for the shadcn Attachment + Questionnaire flow (~1–3s):
/// 1. Runs YuNet face detection + Domain/Sharpness stats in Rust (<30 ms)
/// 2. Runs a single-shot 384px vision caption via local Ollama (no 21-tool overhead) to describe
///    the image and read any visible text
/// 3. Returns ONLY logical, context-aware Questionnaire choices (e.g., never offers Jawi OCR or
///    Face ID on a blurry cat photo!).
async fn canvas_inspect_image(
    State(state): State<AdminState>,
    Json(payload): Json<InspectImagePayload>,
) -> Response {
    let raw_url = payload.image_data_url.trim();
    let b64_clean = if let Some(idx) = raw_url.find("base64,") {
        &raw_url[idx + 7..]
    } else {
        raw_url
    };
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64_clean) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Invalid base64 image data." })),
        )
            .into_response();
    };
    if bytes.is_empty() || bytes.len() > MAX_CANVAS_IMAGE_BYTES {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "status": "error", "reason": "Image payload empty or too large." })),
        )
            .into_response();
    }

    let tmp_path = std::env::temp_dir().join(format!("arkib_inspect_{}.jpg", Uuid::new_v4().simple()));
    if fs::write(&tmp_path, &bytes).is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "status": "error", "reason": "Failed writing temp image." })),
        )
            .into_response();
    }

    // Step 1: Fast deterministic YuNet face count + YOLOv8n object detection + domain/quality metrics
    let engine = state.service.engine.clone();
    let cfg_clone = state.service.cfg.clone();
    let tmp_clone = tmp_path.clone();
    let (face_count, is_natural_scene, is_blurry, yolo_objects, b64_small) = tokio::task::spawn_blocking(move || {
        let faces = engine.extract_features_from_path(&tmp_clone).map(|v| v.len()).unwrap_or(0);
        let loaded = crate::vision_ops::load_rgb_image(&tmp_clone).ok();
        let is_nat = loaded
            .as_ref()
            .map(|img| crate::conservation::classify_image_domain(&img.to_rgb8()).is_natural_scene)
            .unwrap_or(true);
        let yolo_objs: Vec<Value> = loaded
            .as_ref()
            .and_then(|img| crate::ocr_pipeline::detect_objects_yolov8n(&cfg_clone, img).ok())
            .unwrap_or_default()
            .into_iter()
            .take(10)
            .map(|o| json!({ "label": o.label, "confidence": o.confidence, "bbox": o.bbox, "detector": o.detector }))
            .collect();
        let blurry = crate::conservation::analyze_image_quality_and_conservation(&tmp_clone)
            .ok()
            .and_then(|v| v["image_quality"]["readability"]["sharpness_index"].as_f64())
            .is_some_and(|s| s < 14.0);
        let small = crate::vision_ops::encode_image_bytes_b64(&bytes, 384, 78)
            .unwrap_or_else(|_| base64::engine::general_purpose::STANDARD.encode(&bytes));
        (faces, is_nat, blurry, yolo_objs, small)
    })
    .await
    .unwrap_or((0, true, false, Vec::new(), b64_clean.to_string()));
    let _ = fs::remove_file(&tmp_path);

    // Step 2: Fast single-shot local Ollama vision description (384px, no tool schemas)
    let mut description = String::new();
    let mut extracted_text = String::new();
    let mut has_text = false;
    let mut has_jawi = false;
    let mut category = if face_count > 0 {
        "portrait".to_string()
    } else if !is_natural_scene {
        "manuscript".to_string()
    } else {
        "photo".to_string()
    };

    let prompt = "Inspect this image briefly. Reply ONLY with JSON (no markdown): \
{\"description\":\"1 short factual sentence in Bahasa Melayu Malaysia (DBP, NO Indonesian words like bisa/kantor/arsip/foto)\",\
\"has_text\":false,\"has_jawi\":false,\"extracted_text\":\"short visible text if any else empty\",\
\"category\":\"portrait|manuscript|signage|animal_or_object|scene\"}";

    let body = json!({
        "model": state.service.cfg.vision_model,
        "stream": false,
        "think": false,
        "keep_alive": "30m",
        "options": {
            "num_ctx": crate::config::OLLAMA_UNIFORM_NUM_CTX,
            "temperature": 0.1,
            "num_predict": 110
        },
        "messages": [{
            "role": "user",
            "content": prompt,
            "images": [b64_small]
        }]
    });

    if let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        && let Ok(resp) = client.post(&state.service.cfg.ollama_url).json(&body).send().await
        && resp.status().is_success()
        && let Ok(val) = resp.json::<Value>().await
        && let Some(raw) = val["message"]["content"].as_str()
    {
        let clean = raw.rfind("</think>").map(|i| &raw[i + 8..]).unwrap_or(raw).trim();
        if let (Some(s), Some(e)) = (clean.find('{'), clean.rfind('}'))
            && let Ok(parsed) = serde_json::from_str::<Value>(&clean[s..=e])
        {
            if let Some(d) = parsed["description"].as_str() {
                let (dbp_desc, _, _) = crate::translate::apply_dbp_lexical_gate(d.trim());
                description = dbp_desc;
            }
            has_text = parsed["has_text"].as_bool().unwrap_or(false);
            has_jawi = parsed["has_jawi"].as_bool().unwrap_or(false);
            if let Some(t) = parsed["extracted_text"].as_str() {
                extracted_text = t.trim().to_string();
                if !extracted_text.is_empty() {
                    has_text = true;
                }
            }
            if let Some(c) = parsed["category"].as_str()
                && !c.trim().is_empty()
            {
                category = c.trim().to_ascii_lowercase();
            }
        }
    }

    if description.is_empty() {
        description = if face_count > 0 {
            format!("Gambar potret dengan {face_count} wajah manusia dikesan.")
        } else if !is_natural_scene {
            "Imbasan dokumen atau manuskrip arkib dikesan.".to_string()
        } else if is_blurry {
            "Gambar dikesan agak kabur dan berpotensi untuk ditajamkan.".to_string()
        } else {
            "Gambar dimuat naik dan sedia untuk diproses.".to_string()
        };
    }

    // Step 3: Build ONLY logical, context-aware Questionnaire choices
    let suggested_actions: Vec<Value> = if has_jawi || category == "manuscript" || (!is_natural_scene && has_text) {
        vec![
            json!({ "key": "1", "label": "Baca & Transkripsi Jawi → Rumi (DBP)", "sub": "Ekstrak tulisan Jawi dan sahkan ejaan rasmi DBP", "prompt": "Baca dan transkripsikan tulisan Jawi/teks dalam dokumen ini ke Bahasa Melayu (DBP)." }),
            json!({ "key": "2", "label": "Pulihara Manuskrip (Bacaan & OCR)", "sub": "Ratakan pencahayaan & buang kekuningan tanpa mengubah huruf", "prompt": "Enhance this Jawi manuscript for reading and OCR" }),
            json!({ "key": "3", "label": "Ringkaskan / Terjemah (DBP)", "sub": "Jana ringkasan arkib atau terjemahan Bahasa Melayu rasmi", "prompt": "Ringkaskan kandungan dokumen ini dalam Bahasa Melayu Malaysia (DBP)." }),
            json!({ "key": "4", "label": "Nilai Kerosakan & Ketulenan", "sub": "Semak tahap kerosakan kertas, pudar, atau kulat", "prompt": "Nilai tahap kerosakan, kualiti imej, dan ketulenan dokumen arkib ini." }),
        ]
    } else if has_text || category == "signage" {
        vec![
            json!({ "key": "1", "label": "Baca Teks / Papan Tanda (OCR)", "sub": "Ekstrak teks Jawi & Rumi yang kelihatan pada gambar", "prompt": "Baca semua teks Jawi dan Rumi yang terdapat dalam gambar ini." }),
            json!({ "key": "2", "label": "Pulihara & Tajamkan Gambar", "sub": "Tingkatkan kejelasan gambar tanpa merosakkan warna asal", "prompt": "Pulihkan dan tajamkan gambar ini serta paparkan perbandingan sebelum dan selepas." }),
            json!({ "key": "3", "label": "Semak Ketulenan Gambar", "sub": "Analisis metadata, tanda AI, atau suntingan", "prompt": "Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI." }),
        ]
    } else if face_count > 0 || category == "portrait" {
        vec![
            json!({ "key": "1", "label": "Cam Wajah & Profil Identiti", "sub": "Semak individu ini dalam direktori identiti arkib", "prompt": "Kenal pasti wajah dalam gambar yang dimuat naik dan paparkan profil arkib yang sepadan." }),
            json!({ "key": "2", "label": "Pulihara Wajah Potret", "sub": "Baiki kekaburan wajah untuk salinan paparan visual", "prompt": "Pulihara wajah dalam gambar potret ini dengan mod face_restore." }),
            json!({ "key": "3", "label": "Tingkatkan Resolusi Gambar (2×)", "sub": "Tajamkan keseluruhan gambar dan bandingkan sebelum & selepas", "prompt": "Tingkatkan resolusi dan kejelasan gambar ini (2×) serta paparkan perbandingan sebelum dan selepas." }),
            json!({ "key": "4", "label": "Semak Ketulenan & Tanda AI", "sub": "Kesan sebarang manipulasi, deepfake, atau watermark AI", "prompt": "Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI." }),
        ]
    } else {
        // Animal (e.g., cat), object, or general scene: NO Jawi OCR and NO Face ID!
        let enhance_label = if is_blurry {
            "Tajamkan & Pulihara Gambar Kabur (4×)"
        } else {
            "Tingkatkan Resolusi & Kejelasan Gambar (2×)"
        };
        let enhance_prompt = if is_blurry {
            "Tajamkan dan tingkatkan resolusi gambar kabur ini (4×) serta paparkan perbandingan sebelum dan selepas."
        } else {
            "Pulihkan dan tingkatkan kualiti gambar ini (2×) serta paparkan perbandingan sebelum dan selepas."
        };
        vec![
            json!({ "key": "1", "label": enhance_label, "sub": "Pulihkan kejelasan gambar dan tunjukkan perbandingan sebelum & selepas", "prompt": enhance_prompt }),
            json!({ "key": "2", "label": "Semak Ketulenan & Tanda AI", "sub": "Analisis metadata, tanda janaan AI, atau suntingan imej", "prompt": "Semak ketulenan gambar ini dan analisis sebarang tanda suntingan atau AI." }),
            json!({ "key": "3", "label": "Nilai Kualiti Imej", "sub": "Semak resolusi, pencahayaan, dan tahap kejelasan gambar", "prompt": "Nilai kualiti resolusi, pencahayaan, dan kejelasan gambar ini." }),
        ]
    };

    Json(json!({
        "status": "ok",
        "description": description,
        "extracted_text": extracted_text,
        "has_text": has_text,
        "has_jawi": has_jawi,
        "face_count": face_count,
        "yolo_objects": yolo_objects,
        "is_blurry": is_blurry,
        "is_natural_scene": is_natural_scene,
        "category": category,
        "suggested_actions": suggested_actions,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn test_canvas_jawi_preview_deterministic() {
        let res = decode_jawi_text(
            "مک تتکال ايت سݢل راج٢ دان اورڠ بسر٢ ڤون برهيمڤون دباليروڠ سري".to_string(),
        )
        .unwrap();
        assert_eq!(
            res["standard_malay_rumi_text"],
            "maka tatkala itu segala raja-raja dan orang besar-besar pun berhimpun di balairung seri"
        );
        assert_eq!(res["coverage_pct"], 100.0);
    }

    #[test]
    fn test_canvas_ocr_edit_admin_commit_and_lexicon_dedup() {
        let base =
            std::env::temp_dir().join(format!("arkib_canvas_ocr_test_{}", Uuid::new_v4().simple()));
        let mut cfg = AppConfig::load();
        cfg.project_root = base.clone();
        cfg.documents_dir = base.join("data").join("processed").join("documents");
        cfg.revisions_dir = base.join("data").join("interim").join("revisions");
        fs::create_dir_all(&cfg.documents_dir).unwrap();

        let pairs = vec![
            LexiconPair {
                jawi: "تستجاوي".into(),
                rumi: "testjawi".into(),
            },
            LexiconPair {
                jawi: "تستجاوي".into(),
                rumi: "testjawi".into(),
            },
        ];
        let out = apply_ocr_edit_to_archive(
            &cfg,
            Some("surat_sultan_01"),
            Some("Surat Sultan 01"),
            "سورت سلطان ١٣ محرم ١٣٢٤",
            "Surat Sultan 13 Muharam 1324H",
            "Verified by archivist",
            &pairs,
            true,
        )
        .unwrap();
        assert_eq!(out["status"], "saved_by_admin");
        assert_eq!(out["verified_by_human"], true);
        assert_eq!(out["lexicon_added"], 1);

        let meta_raw = fs::read_to_string(
            cfg.documents_dir
                .join("surat_sultan_01")
                .join("metadata.json"),
        )
        .unwrap();
        let meta: Value = serde_json::from_str(&meta_raw).unwrap();
        assert_eq!(meta["verified_by_human"], true);
        assert_eq!(meta["hijri_date"], "13 Muharam 1324H");
        assert_eq!(meta["gregorian_date_masihi"], "1906-03-09");

        // Second append of the same word must deduplicate to 0
        let added_again = append_verified_lexicon_pairs(&cfg, &pairs).unwrap();
        assert_eq!(added_again, 0);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_canvas_enrollment_private_key_routing_and_image_decode() {
        // Test base64 image decode + validation
        let img = RgbImage::from_pixel(32, 32, Rgb([100, 120, 140]));
        let mut jpeg_buf = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg_buf),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let b64 = format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&jpeg_buf)
        );
        let decoded = decode_canvas_image_base64(&b64).unwrap();
        assert_eq!(decoded, jpeg_buf);

        // Enforce private-key classification even when sensitive fields are sent under public_fields!
        let base = std::env::temp_dir().join(format!(
            "arkib_canvas_sess_test_{}",
            Uuid::new_v4().simple()
        ));
        let mut cfg = AppConfig::load();
        cfg.project_root = base.clone();
        cfg.people_groups_file = base.join("people_groups.json");

        let mut pub_map = Map::new();
        pub_map.insert("no_kp".into(), Value::String("900101-14-1234".into()));
        pub_map.insert("phone".into(), Value::String("012-3456789".into()));
        pub_map.insert("department".into(), Value::String("Pemuliharaan".into()));
        pub_map.insert("description".into(), Value::String("Archivist".into()));
        let mut priv_map = Map::new();
        priv_map.insert("email".into(), Value::String("user@arkib.gov.my".into()));

        let proposed =
            build_classified_proposed_metadata(&cfg, "Staff", &pub_map, &priv_map, "Test note");
        assert_eq!(proposed["description"], "Archivist");
        let od = proposed["other_details"].as_object().unwrap();
        assert_eq!(od["no_kp"]["visibility"], "private");
        assert_eq!(od["phone"]["visibility"], "private");
        assert_eq!(od["email"]["visibility"], "private");
        assert_eq!(od["department"]["visibility"], "public");

        // Test save + stale cleanup of canvas sessions
        let mut m = Map::new();
        m.insert("raw_jawi_text".into(), Value::String("سجاره".into()));
        let sid = save_canvas_session(&cfg, "ocr", m).unwrap();
        assert!(
            canvas_sessions_dir(&cfg)
                .join(format!("ocr_{sid}.json"))
                .is_file()
        );
        let (removed, _) = cleanup_stale_canvas_sessions(&cfg, 0);
        assert_eq!(removed, 1);
        let _ = fs::remove_dir_all(&base);
    }
}
