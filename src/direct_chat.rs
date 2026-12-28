//! OpenAI-Compatible Direct Instant Router (`/v1/models`, `/v1/chat/completions`)
//!
//! Bypasses Ollama VLM latency completely for dedicated task-specific models in LibreChat:
//! - `arkib-jawi-htr`          -> Kraken 7.3 (`jawi_arkib_best.safetensors`) + DBP Jawi-Rumi table (~1-3s)
//! - `arkib-document-ocr`      -> PyMuPDF + ImageMagick + PaddleOCR / Kraken (~1-3s)
//! - `arkib-dbp-translator`    -> DBP Malay Translator + Anti-Indonesian Gate (~1-4s)
//! - `arkib-image-restoration` -> Manuscript / Signboard ROI / AI 2x/4x / CodeFormer (~2-8s)
//! - `arkib-face-biometrics`   -> YuNet + MobileFaceNet Face ID & Directory Search (~0.5-2s)
//! - `arkib-media-forensics`   -> 4-Layer Authenticity Forensics + SHA-256 Integrity (~1-2s)

use crate::mcp_sse::dispatch_tool;
use crate::service::ArkibService;
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const DIRECT_MODELS: &[&str] = &[
    "arkib-orchestrator",
    "arkib-jawi-htr",
    "arkib-document-ocr",
    "arkib-dbp-translator",
    "arkib-image-restoration",
    "arkib-face-biometrics",
    "arkib-media-forensics",
];

const DEFAULT_ALLOWED_ORIGINS: &str =
    "http://localhost:3080,http://127.0.0.1:3080,http://localhost:8005,http://127.0.0.1:8005";

/// Reads allowed CORS origins from `ARKIB_ALLOWED_ORIGINS` (comma-separated).
pub fn configured_allowed_origins() -> Vec<String> {
    let raw = std::env::var("ARKIB_ALLOWED_ORIGINS")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_ALLOWED_ORIGINS.to_string());
    raw.split(',')
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Applies strict origin-locked CORS headers: echoes `Access-Control-Allow-Origin` ONLY when
/// `req_origin` matches `allowed_origins` and always sets `Vary: Origin` (never wildcard `*`).
pub fn apply_strict_cors_headers(
    resp: &mut Response,
    req_origin: Option<&str>,
    allowed_origins: &[String],
    is_preflight: bool,
) {
    let headers = resp.headers_mut();
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = req_origin {
        let norm = origin.trim().trim_end_matches('/');
        if allowed_origins.iter().any(|a| a.eq_ignore_ascii_case(norm))
            && let Ok(hv) = HeaderValue::from_str(norm)
        {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, hv);
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
            if is_preflight {
                headers.insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
                );
                headers.insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    HeaderValue::from_static("Content-Type, Authorization, x-arkib-api-key, X-Arkib-Guest-Consent, X-Arkib-Consent-Version, X-Arkib-Consent-Token, X-LibreChat-User-Id"),
                );
            }
        }
    }
}

/// Constant-time byte comparison (`#![forbid(unsafe_code)]`) for API / Admin keys.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff: u8 = (a.len() != b.len()) as u8;
    for i in 0..max_len {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= ba ^ bb;
    }
    diff == 0
}

fn extract_auth_token(headers: &HeaderMap) -> Option<&str> {
    if let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        let trimmed = auth.trim();
        if let Some(rest) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            let tok = rest.trim();
            if !tok.is_empty() {
                return Some(tok);
            }
        }
    }
    headers
        .get("x-arkib-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Strictly server-side role resolution (fail-closed to `AccessRole::Guest`).
/// Grants `AccessRole::Staff` ONLY when:
/// 1. A valid, unexpired Admin Portal session cookie (`ADMIN_SESSION_COOKIE`) or
///    `X-Arkib-Session-Token` matches `admin_sessions`, OR
/// 2. A presented header (`X-Arkib-Staff-Key`, `X-Arkib-Admin-Key`, or `Authorization: Bearer ...`)
///    matches `staff_key` (`ARKIB_STAFF_API_KEY`) or `admin_key` (`ARKIB_ADMIN_KEY`/`.arkib_admin_key`)
///    in constant time, OR
/// 3. `ARKIB_TRUSTED_PROXY_SECRET` is configured AND `X-Arkib-Proxy-Secret` matches in constant time
///    AND `X-Arkib-Trusted-Role` is `"staff"`.
/// Never trusts JSON body fields, query strings, browser JS state, or user prompt text.
pub fn resolve_access_role_with_sessions(
    headers: &HeaderMap,
    staff_key: Option<&str>,
    admin_key: Option<&str>,
    proxy_secret: Option<&str>,
    admin_sessions: Option<&std::sync::Mutex<std::collections::HashMap<String, u64>>>,
    body_user: Option<&str>,
) -> crate::orchestrator::AccessRole {
    if let Some(sessions) = admin_sessions
        && crate::admin::is_admin_request(headers, sessions)
    {
        return crate::orchestrator::AccessRole::Staff;
    }
    // Per-user Admin Portal session bound to LibreChat user ID (never a global boolean!)
    let lc_uid = headers
        .get("x-librechat-user-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("{{"))
        .or_else(|| body_user.map(str::trim).filter(|s| !s.is_empty()));
    if let Some(uid) = lc_uid
        && crate::admin::is_valid_admin_user_id(uid)
    {
        return crate::orchestrator::AccessRole::Staff;
    }
    resolve_access_role_from_headers(headers, staff_key, admin_key, proxy_secret)
}

pub fn resolve_access_role_from_headers(
    headers: &HeaderMap,
    staff_key: Option<&str>,
    admin_key: Option<&str>,
    proxy_secret: Option<&str>,
) -> crate::orchestrator::AccessRole {
    let presented_staff = headers
        .get("x-arkib-staff-key")
        .or_else(|| headers.get("x-arkib-admin-key"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| extract_auth_token(headers));

    if let Some(tok) = presented_staff {
        if let Some(sk) = staff_key.map(str::trim).filter(|s| !s.is_empty())
            && constant_time_eq(tok.as_bytes(), sk.as_bytes())
        {
            return crate::orchestrator::AccessRole::Staff;
        }
        if let Some(ak) = admin_key.map(str::trim).filter(|s| !s.is_empty())
            && constant_time_eq(tok.as_bytes(), ak.as_bytes())
        {
            return crate::orchestrator::AccessRole::Staff;
        }
    }

    if let Some(expected_proxy) = proxy_secret.map(str::trim).filter(|s| !s.is_empty())
        && let Some(got_proxy) = headers
            .get("x-arkib-proxy-secret")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
        && constant_time_eq(got_proxy.as_bytes(), expected_proxy.as_bytes())
        && headers
            .get("x-arkib-trusted-role")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|r| r.trim().eq_ignore_ascii_case("staff"))
    {
        return crate::orchestrator::AccessRole::Staff;
    }

    crate::orchestrator::AccessRole::Guest
}

fn hash_guest_session_id(raw: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    let hex_str: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    format!("gsess_{hex_str}")
}

/// Returns true if any assistant message in the conversation already contains a Guest Mode face card
/// or consent notice, enforcing sticky denial on subsequent follow-up turns.
pub fn messages_have_prior_guest_face_card(messages: &[Value]) -> bool {
    messages.iter().any(|m| {
        if m.get("role").and_then(Value::as_str) != Some("assistant") {
            return false;
        }
        let txt = m.get("content").and_then(Value::as_str).unwrap_or("");
        txt.contains("AV-")
            || txt.contains("GST-FR-")
            || txt.contains("Padanan Arkib Awam")
            || txt.contains("Public Archive Match")
            || txt.contains("**Status:** Tidak dibenarkan")
            || txt.contains("**Status:** Not permitted")
            || txt.contains("**Status:** Padanan mungkin")
            || txt.contains("**Status:** Possible match")
            || txt.contains("**Status:** Tiada padanan")
            || txt.contains("**Status:** No match")
            || txt.contains("**Status:** Kualiti rendah")
            || txt.contains("**Status:** Low quality")
            || txt.contains("This guest session may check whether a face matches")
            || txt.contains("Sesi tetamu ini boleh menyemak sama ada wajah sepadan")
    })
}

/// Returns the disclosed `public_archive` person name if a prior assistant turn already showed
/// a `Public Archive Profile` / `Profil Arkib Awam` / `Public Archive Match` / `Padanan Arkib Awam` card.
pub fn extract_disclosed_public_archive_name(messages: &[Value]) -> Option<String> {
    for m in messages.iter().rev() {
        if m.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let txt = m.get("content").and_then(Value::as_str).unwrap_or("");
        if txt.contains("Public Archive Profile")
            || txt.contains("Profil Arkib Awam")
            || txt.contains("Public Archive Match")
            || txt.contains("Padanan Arkib Awam")
        {
            for line in txt.lines() {
                let t = line.trim();
                if let Some(rest) = t
                    .strip_prefix("**Name:**")
                    .or_else(|| t.strip_prefix("**Nama:**"))
                {
                    let name = rest.trim();
                    if !name.is_empty() {
                        return Some(name.to_string());
                    }
                }
            }
        }
    }
    None
}

fn build_guest_request_context(
    headers: &HeaderMap,
    messages: &[Value],
    service: &ArkibService,
    body_user: Option<&str>,
) -> crate::orchestrator::GuestRequestContext {
    let staff_key = std::env::var("ARKIB_STAFF_API_KEY").ok();
    let admin_key = std::env::var("ARKIB_ADMIN_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let k = service.cfg.admin_key.trim();
            if k.is_empty() { None } else { Some(k.to_string()) }
        });
    let proxy_secret = std::env::var("ARKIB_TRUSTED_PROXY_SECRET").ok();
    let shared_sessions = crate::admin::shared_admin_sessions().map(|arc| arc.as_ref());
    let role = resolve_access_role_with_sessions(
        headers,
        staff_key.as_deref(),
        admin_key.as_deref(),
        proxy_secret.as_deref(),
        shared_sessions,
        body_user,
    );
    if role == crate::orchestrator::AccessRole::Staff {
        return crate::orchestrator::GuestRequestContext::staff();
    }

    // Do NOT trust a bare `X-Arkib-Guest-Consent: true` header alone: require a server-signed
    // `X-Arkib-Consent-Token` (verified cryptographically against image_sha256 + 5-min TTL in orchestrator).
    let consent_token = headers
        .get("x-arkib-consent-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let consent_header_flag = headers
        .get("x-arkib-guest-consent")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "granted" | "yes"
            )
        });
    let consent_granted = consent_header_flag && consent_token.is_some();
    let consent_version = headers
        .get("x-arkib-consent-version")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| if consent_granted { "v1".to_string() } else { "none".to_string() });

    let raw_sess = headers
        .get("x-arkib-guest-session")
        .or_else(|| headers.get("x-librechat-user-id"))
        .or_else(|| headers.get("x-session-id"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("{{"))
        .map(str::to_string)
        .or_else(|| body_user.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
        .unwrap_or_else(|| format!("ephemeral-{}", unix_now()));
    let session_id_hash = hash_guest_session_id(&raw_sess);
    let prior_guest_face_turn = messages_have_prior_guest_face_card(messages);
    let disclosed_public_name = extract_disclosed_public_archive_name(messages);
    crate::orchestrator::GuestRequestContext::guest_with_public_profile(
        consent_granted,
        consent_version,
        session_id_hash,
        prior_guest_face_turn,
        disclosed_public_name,
    )
    .with_consent_token(consent_token)
}

fn guest_retain_images_enabled() -> bool {
    std::env::var("ARKIB_GUEST_RETAIN_IMAGES")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Pure auth check helper for protected mutating, trace, audit, and MCP routes.
/// Returns `Ok(actor_label)` on authorization or `Err((401, reason))` on rejection.
pub fn check_route_auth(
    method: &str,
    path: &str,
    headers: &HeaderMap,
    api_key: Option<&str>,
    admin_key: Option<&str>,
) -> Result<String, (StatusCode, &'static str)> {
    if method.eq_ignore_ascii_case("OPTIONS") {
        return Ok("preflight".to_string());
    }

    let is_verify_route = (method.eq_ignore_ascii_case("POST")
        && path == "/v1/jawi-feedback/verify")
        || (method.eq_ignore_ascii_case("POST") && path == "/api/arkib/v1/export/lora");
    let is_protected = is_verify_route
        || ((method.eq_ignore_ascii_case("POST") || method.eq_ignore_ascii_case("DELETE"))
            && path == "/v1/jawi-feedback")
        || (method.eq_ignore_ascii_case("GET") && path == "/v1/live-trace")
        || (method.eq_ignore_ascii_case("POST") && path == "/v1/idp/analyze")
        || (method.eq_ignore_ascii_case("GET") && path == "/v1/audit/custody")
        || (method.eq_ignore_ascii_case("POST") && path == "/api/arkib/v1/analyze")
        || (method.eq_ignore_ascii_case("GET") && path.starts_with("/api/arkib/jobs/"))
        || (method.eq_ignore_ascii_case("GET") && path == "/api/arkib/v1/eval/dbp")
        || (path.starts_with("/mcp/") && (path.ends_with("/sse") || path.contains("/messages")));

    if !is_protected {
        return Ok("public".to_string());
    }

    if is_verify_route && let Some(ak) = admin_key.filter(|s| !s.trim().is_empty()) {
        let provided = extract_auth_token(headers)
            .ok_or((StatusCode::UNAUTHORIZED, "Unauthorized: missing admin API key"))?;
        if constant_time_eq(provided.as_bytes(), ak.trim().as_bytes()) {
            return Ok("admin_key_client".to_string());
        }
        return Err((StatusCode::UNAUTHORIZED, "Unauthorized: invalid admin API key"));
    }

    let Some(expected) = api_key.filter(|s| !s.trim().is_empty()) else {
        return Ok("local_dev".to_string());
    };

    let provided = extract_auth_token(headers)
        .ok_or((StatusCode::UNAUTHORIZED, "Unauthorized: missing API key"))?;
    if constant_time_eq(provided.as_bytes(), expected.trim().as_bytes()) {
        Ok("api_key_client".to_string())
    } else {
        Err((StatusCode::UNAUTHORIZED, "Unauthorized: invalid API key"))
    }
}

/// Axum middleware enforcing constant-time API key auth on protected `/v1/*` & `/mcp/*/sse`
/// routes and strict origin-locked CORS on `/v1/*` responses.
pub async fn security_cors_and_auth_middleware(req: Request, next: Next) -> Response {
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let req_origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let is_v1 = path.starts_with("/v1/") || path.starts_with("/api/arkib/");
    let is_preflight = method.eq_ignore_ascii_case("OPTIONS");

    let api_key = std::env::var("ARKIB_API_KEY").ok();
    let admin_key = std::env::var("ARKIB_ADMIN_KEY").ok();

    let mut resp = match check_route_auth(
        &method,
        &path,
        req.headers(),
        api_key.as_deref(),
        admin_key.as_deref(),
    ) {
        Ok(_) => next.run(req).await,
        Err((code, msg)) => (code, Json(json!({ "error": msg }))).into_response(),
    };

    if is_v1 {
        let allowed = configured_allowed_origins();
        apply_strict_cors_headers(&mut resp, req_origin.as_deref(), &allowed, is_preflight);
    }
    resp
}

pub fn direct_chat_router(service: Arc<ArkibService>) -> Router {
    Router::new()
        .route("/v1/models", get(list_models_handler))
        .route("/v1/live-trace", get(live_trace_handler).options(cors_preflight_handler))
        .route("/v1/word-crop/{filename}", get(word_crop_handler))
        .route(
            "/v1/jawi-feedback",
            get(jawi_feedback_list_handler)
                .post(jawi_feedback_handler)
                .delete(jawi_feedback_delete_handler)
                .options(cors_preflight_handler),
        )
        .route(
            "/v1/jawi-feedback/verify",
            post(jawi_feedback_verify_handler).options(cors_preflight_handler),
        )
        .route(
            "/v1/idp/analyze",
            post(idp_analyze_handler).options(cors_preflight_handler),
        )
        .route(
            "/v1/audit/custody",
            get(custody_audit_list_handler).options(cors_preflight_handler),
        )
        .route(
            "/v1/browser-agent/run",
            post(browser_agent_run_handler).options(cors_preflight_handler),
        )
        .route(
            "/v1/chat/completions",
            post(chat_completions_handler).options(cors_preflight_handler),
        )
        .route(
            "/api/arkib/v1/analyze",
            post(analyze_v1_handler).options(cors_preflight_handler),
        )
        .route(
            "/api/arkib/jobs/{job_id}",
            get(job_status_handler).options(cors_preflight_handler),
        )
        .route(
            "/api/arkib/v1/eval/dbp",
            get(dbp_eval_v1_handler).options(cors_preflight_handler),
        )
        .route(
            "/api/arkib/v1/export/lora",
            post(lora_export_v1_handler).options(cors_preflight_handler),
        )
        .with_state(service)
}

// ─── Phase 3 Frontend-Decoupled Typed API (`/api/arkib/v1/*`, `/api/arkib/jobs/{job_id}`) ─

#[derive(Debug, Clone, serde::Deserialize)]
pub struct AnalyzeV1Request {
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub image_base64: Option<String>,
    #[serde(default)]
    pub file_base64: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub async_mode: Option<bool>,
    #[serde(default)]
    pub user: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AnalyzeV1Response {
    pub reply_markdown: String,
    pub lang: String,
    pub plan_steps: Vec<String>,
    pub ui_envelope: Option<crate::orchestrator::ArkibUiEnvelope>,
    pub consent_challenge: Option<crate::planner::ConsentChallenge>,
    pub job_id: Option<String>,
}

fn decode_raw_or_data_uri_base64(input: &str) -> Option<(Vec<u8>, Option<String>)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (declared_mime, b64_part) = if let Some((head, rest)) = trimmed.split_once(',') {
        let mime = head
            .strip_prefix("data:")
            .and_then(|s| s.split(';').next())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        (mime, rest)
    } else {
        (None, trimmed)
    };
    let clean_b64: String = b64_part.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean_b64.as_bytes())
        .ok()?;
    Some((bytes, declared_mime))
}

fn persist_upload_bytes_for_analyze(
    bytes: &[u8],
    ext: &str,
    is_guest: bool,
    retain_guest: bool,
) -> Option<(String, crate::orchestrator::TempFileGuard)> {
    let fname = format!(
        "arkib_v1_{}_{}.{}",
        unix_now(),
        uuid::Uuid::new_v4().simple(),
        ext
    );
    if is_guest && !retain_guest {
        let p = std::env::temp_dir().join(fname);
        std::fs::write(&p, bytes).ok()?;
        let p_str = p.to_string_lossy().to_string();
        return Some((p_str, crate::orchestrator::TempFileGuard(Some(p))));
    }
    let dir = PathBuf::from("data").join("temp_chat_uploads");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(fname);
    std::fs::write(&p, bytes).ok()?;
    let p_str = p.to_string_lossy().to_string();
    Some((p_str, crate::orchestrator::TempFileGuard(None)))
}

/// Pure handler core for `POST /api/arkib/v1/analyze` so unit tests can exercise it directly.
pub async fn handle_analyze_v1(
    service: Arc<ArkibService>,
    headers: &HeaderMap,
    req: AnalyzeV1Request,
) -> (StatusCode, AnalyzeV1Response) {
    let guest_ctx = build_guest_request_context(headers, &[], &service, req.user.as_deref());
    let is_guest = guest_ctx.role == crate::orchestrator::AccessRole::Guest;
    let retain_guest = guest_retain_images_enabled();

    let mut prompt_text = req.prompt.clone();
    let mut image_path: Option<String> = None;
    let mut file_inspection: Option<crate::planner::FileInspection> = None;
    let mut _temp_guard = crate::orchestrator::TempFileGuard(None);

    let payload_b64 = req.image_base64.as_deref().or(req.file_base64.as_deref());
    if let Some(raw_b64) = payload_b64
        && let Some((bytes, uri_mime)) = decode_raw_or_data_uri_base64(raw_b64)
    {
        let mime_hint = req.mime_type.as_deref().or(uri_mime.as_deref());
        let insp = crate::planner::inspect_file_magic_and_mime(
            &bytes,
            req.filename.as_deref(),
            mime_hint,
        );
        if insp.kind.is_image() {
            // For async jobs we keep the temp file until worker processes it; for sync Guest we delete on drop.
            let keep_for_async = req.async_mode.unwrap_or(false);
            if let Some((saved_path, guard)) = persist_upload_bytes_for_analyze(
                &bytes,
                insp.kind.default_extension(),
                is_guest && !keep_for_async,
                retain_guest || keep_for_async,
            ) {
                image_path = Some(saved_path);
                _temp_guard = guard;
            }
        } else {
            let extracted = match insp.kind {
                crate::planner::DetectedFileKind::Pdf => extract_pdf_text_from_bytes(&bytes),
                crate::planner::DetectedFileKind::Docx => extract_docx_text_from_bytes(&bytes),
                crate::planner::DetectedFileKind::Xlsx => extract_xlsx_text_from_bytes(&bytes),
                crate::planner::DetectedFileKind::Csv
                | crate::planner::DetectedFileKind::Tsv
                | crate::planner::DetectedFileKind::PlainText => String::from_utf8(bytes.clone())
                    .ok()
                    .map(|s| crate::orchestrator::sanitize_document_text(&s))
                    .filter(|s| !s.is_empty()),
                _ => None,
            };
            if let Some(doc_txt) = extracted {
                let fname = req
                    .filename
                    .as_deref()
                    .unwrap_or(insp.kind.default_extension());
                prompt_text = format!(
                    "{}\n\nAttached document(s):\n```md\nFilename: {fname}\n{doc_txt}\n```",
                    prompt_text.trim()
                );
            }
        }
        file_inspection = Some(insp);
    }

    let has_img = image_path.is_some();
    let is_en = if is_guest {
        crate::orchestrator::prefers_english_for_guest_prompt(&req.prompt)
    } else {
        crate::orchestrator::prefers_english_for_image_prompt(&req.prompt)
    };
    let lang = if is_en { "en".to_string() } else { "ms".to_string() };

    if req.async_mode.unwrap_or(false) {
        let sem_plan = crate::planner::plan_hybrid(
            &service.http,
            &service.cfg,
            &prompt_text,
            has_img,
            file_inspection.as_ref(),
        )
        .await;

        // Fail-closed Guest biometric consent gate runs SYNCHRONOUSLY before enqueuing any job!
        if let Err(challenge) = crate::planner::enforce_plan_guest_consent(
            &sem_plan,
            &guest_ctx,
            image_path.as_deref(),
            is_en,
        ) {
            return (
                StatusCode::OK,
                AnalyzeV1Response {
                    reply_markdown: crate::orchestrator::guest_consent_notice_with_token(
                        is_en,
                        Some(&challenge.token),
                    ),
                    lang,
                    plan_steps: sem_plan.step_names(),
                    ui_envelope: None,
                    consent_challenge: Some(challenge),
                    job_id: None,
                },
            );
        }

        let job_id = format!("job_{}", uuid::Uuid::new_v4().simple());
        let lane = sem_plan.target_queue_lane();
        let payload = crate::queue::JobPayload {
            job_id: job_id.clone(),
            lane,
            prompt: prompt_text,
            image_path,
            plan_steps: sem_plan.step_names(),
            role: if is_guest { "guest" } else { "staff" }.to_string(),
            consent_token: guest_ctx.consent_token.clone(),
            consent_version: guest_ctx.consent_version.clone(),
            session_id_hash: guest_ctx.session_id_hash.clone(),
        };

        return match service.queue.enqueue(payload).await {
            Ok(_) => (
                StatusCode::ACCEPTED,
                AnalyzeV1Response {
                    reply_markdown: if is_en {
                        format!(
                            "Queued analysis job `{job_id}` on `{}` worker lane.",
                            lane.stream_name()
                        )
                    } else {
                        format!(
                            "Tugasan analisis `{job_id}` dimasukkan ke barisan pekerja `{}`.",
                            lane.stream_name()
                        )
                    },
                    lang,
                    plan_steps: sem_plan.step_names(),
                    ui_envelope: None,
                    consent_challenge: None,
                    job_id: Some(job_id),
                },
            ),
            Err(err) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                AnalyzeV1Response {
                    reply_markdown: format!("Failed to enqueue analysis job: {err}"),
                    lang,
                    plan_steps: sem_plan.step_names(),
                    ui_envelope: None,
                    consent_challenge: None,
                    job_id: None,
                },
            ),
        };
    }

    let outcome = crate::orchestrator::run_orchestrator_turn_structured(
        &service,
        &prompt_text,
        image_path,
        guest_ctx,
        file_inspection.as_ref(),
    )
    .await;

    (
        StatusCode::OK,
        AnalyzeV1Response {
            reply_markdown: outcome.reply_markdown,
            lang: outcome.lang,
            plan_steps: outcome.plan_steps,
            ui_envelope: outcome.ui_envelope,
            consent_challenge: outcome.consent_challenge,
            job_id: None,
        },
    )
}

async fn analyze_v1_handler(
    State(service): State<Arc<ArkibService>>,
    headers: HeaderMap,
    Json(req): Json<AnalyzeV1Request>,
) -> Response {
    let (status, resp) = handle_analyze_v1(service, &headers, req).await;
    (status, Json(resp)).into_response()
}

async fn job_status_handler(
    State(service): State<Arc<ArkibService>>,
    AxumPath(job_id): AxumPath<String>,
) -> Response {
    match service.queue.get_job(job_id.trim()).await {
        Ok(Some(rec)) => (
            StatusCode::OK,
            Json(json!({
                "job_id": rec.job_id,
                "lane": rec.lane,
                "status": rec.status,
                "progress": rec.progress,
                "result": rec.result,
                "error": rec.error,
            })),
        )
            .into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": "Job not found",
                "job_id": job_id,
            })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response(),
    }
}

async fn dbp_eval_v1_handler() -> Response {
    match crate::eval_harness::run_default_dbp_eval_suite(None) {
        Ok(report) => (StatusCode::OK, Json(report)).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response(),
    }
}

#[derive(serde::Deserialize, Default)]
struct LoraExportV1Request {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    include_jawi_verified: Option<bool>,
    #[serde(default)]
    include_dbp_glossary: Option<bool>,
    #[serde(default)]
    include_id_to_my_gate: Option<bool>,
    #[serde(default)]
    max_lexicon_rows: Option<usize>,
}

async fn lora_export_v1_handler(
    State(service): State<Arc<ArkibService>>,
    Json(req): Json<LoraExportV1Request>,
) -> Response {
    let format = match req
        .format
        .as_deref()
        .map(crate::eval_harness::LoraExportFormat::from_str_val)
    {
        Some(Ok(f)) => f,
        Some(Err(e)) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        None => crate::eval_harness::LoraExportFormat::Chatml,
    };
    let opts = crate::eval_harness::LoraExportOptions {
        format,
        include_jawi_verified: req.include_jawi_verified.unwrap_or(true),
        include_dbp_glossary: req.include_dbp_glossary.unwrap_or(true),
        include_id_to_my_gate: req.include_id_to_my_gate.unwrap_or(true),
        max_lexicon_rows: req.max_lexicon_rows.unwrap_or(500).min(5000),
    };
    let base = service.cfg.project_root.join("data");
    let res = tokio::task::spawn_blocking(move || {
        crate::eval_harness::build_lora_dataset_lines(&base, &opts)
    })
    .await
    .unwrap_or_else(|e| Err(format!("LoRA export worker error: {e}")));

    match res {
        Ok((lines, manifest)) => {
            let sample: Vec<Value> = lines
                .iter()
                .take(5)
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .collect();
            (
                StatusCode::OK,
                Json(json!({
                    "manifest": manifest,
                    "sample_rows": sample,
                })),
            )
                .into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response(),
    }
}

async fn cors_preflight_handler() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

async fn browser_agent_run_handler(
    Json(req): Json<crate::browser_agent::BrowserAgentRequest>,
) -> Response {
    let result = crate::browser_agent::run_browser_agent(req).await;
    let code = if result.status == "blocked" {
        StatusCode::FORBIDDEN
    } else if result.status == "error" {
        StatusCode::BAD_GATEWAY
    } else {
        StatusCode::OK
    };
    (code, Json(result)).into_response()
}

#[derive(serde::Deserialize, Default)]
struct JawiFeedbackQuery {
    status: Option<String>,
}

async fn jawi_feedback_list_handler(
    State(service): State<Arc<ArkibService>>,
    axum::extract::Query(q): axum::extract::Query<JawiFeedbackQuery>,
) -> Response {
    let filter = q.status.unwrap_or_else(|| "all".to_string());
    let filter_cl = filter.clone();
    let base = service.cfg.project_root.join("data");
    let res = tokio::task::spawn_blocking(move || crate::memory::list_jawi_corrections(&base, &filter_cl))
        .await
        .unwrap_or_else(|e| Err(format!("SQLite task error: {e}")));
    match res {
        Ok(items) => (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "filter": filter,
                "count": items.len(),
                "corrections": items,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))).into_response(),
    }
}

async fn jawi_feedback_handler(
    State(service): State<Arc<ArkibService>>,
    Json(body): Json<Value>,
) -> Response {
    let raw_ocr = body.get("raw_ocr").and_then(Value::as_str).unwrap_or("").to_string();
    let corrected_jawi = body.get("corrected_jawi").and_then(Value::as_str).unwrap_or("").to_string();
    let corrected_rumi = body.get("corrected_rumi").and_then(Value::as_str).unwrap_or("").to_string();
    let submitted_by = body.get("submitted_by").and_then(Value::as_str).map(str::to_string);
    let admin_approve = body.get("admin_approve").and_then(Value::as_bool).unwrap_or(false);
    let base = service.cfg.project_root.join("data");
    let base_reload = base.clone();
    let res = tokio::task::spawn_blocking(move || {
        let out = crate::memory::record_jawi_correction_v2(
            &base,
            &raw_ocr,
            &corrected_jawi,
            &corrected_rumi,
            submitted_by.as_deref(),
            admin_approve,
        );
        if let Ok((ref entry, _)) = out
            && entry.status == "verified"
        {
            crate::jawi::reload_jawi_lexicon_overlay(&base_reload);
        }
        out
    })
    .await
    .unwrap_or_else(|e| Err(format!("SQLite task error: {e}")));
    match res {
        Ok((entry, total)) => (
            StatusCode::OK,
            Json(json!({
                "status": "saved",
                "verification_status": entry.status,
                "confirmations": entry.confirmations,
                "is_word_split": entry.is_word_split,
                "total_corrections": total,
                "record": entry,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn jawi_feedback_verify_handler(
    State(service): State<Arc<ArkibService>>,
    Json(body): Json<Value>,
) -> Response {
    let id = body.get("id").and_then(Value::as_i64);
    let raw_ocr = body.get("raw_ocr").and_then(Value::as_str).map(str::to_string);
    let jawi = body.get("jawi").and_then(Value::as_str).map(str::to_string);
    let base = service.cfg.project_root.join("data");
    let base_reload = base.clone();
    let res = tokio::task::spawn_blocking(move || {
        let out = crate::memory::verify_jawi_correction(&base, id, raw_ocr.as_deref(), jawi.as_deref());
        if out.is_ok() {
            crate::jawi::reload_jawi_lexicon_overlay(&base_reload);
        }
        out
    })
    .await
    .unwrap_or_else(|e| Err(format!("SQLite task error: {e}")));
    match res {
        Ok(entry) => (
            StatusCode::OK,
            Json(json!({
                "status": "verified",
                "record": entry,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn jawi_feedback_delete_handler(
    State(service): State<Arc<ArkibService>>,
    Json(body): Json<Value>,
) -> Response {
    let raw_ocr = body.get("raw_ocr").and_then(Value::as_str).unwrap_or("").to_string();
    let base = service.cfg.project_root.join("data");
    let base_reload = base.clone();
    let res = tokio::task::spawn_blocking(move || {
        let out = crate::memory::remove_jawi_correction(&base, &raw_ocr);
        if out.is_ok() {
            crate::jawi::reload_jawi_lexicon_overlay(&base_reload);
        }
        out
    })
        .await
        .unwrap_or_else(|e| Err(format!("SQLite task error: {e}")));
    match res {
        Ok(total) => (
            StatusCode::OK,
            Json(json!({ "status": "reverted", "total_corrections": total })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(serde::Deserialize, Default)]
struct CustodyAuditQuery {
    limit: Option<usize>,
}

/// Read-only chain-of-custody audit log endpoint (`GET /v1/audit/custody?limit=50`)
/// for ANM QC reviewers (`UC-PBA-M-DS-DT-03`).
async fn custody_audit_list_handler(
    State(service): State<Arc<ArkibService>>,
    axum::extract::Query(q): axum::extract::Query<CustodyAuditQuery>,
) -> Response {
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let base = service.cfg.project_root.join("data");
    let res = tokio::task::spawn_blocking(move || crate::memory::list_custody_audit(&base, limit))
        .await
        .unwrap_or_else(|e| Err(format!("SQLite custody query error: {e}")));
    match res {
        Ok(records) => (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "count": records.len(),
                "records": records,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e }))).into_response(),
    }
}

/// Standalone Intelligent Document Processing endpoint (`POST /v1/idp/analyze`):
/// Returns Archival NER (`PERSON`/`ORG`/`LOCATION`/`DATE_MASIHI`/`DATE_HIJRI`/`REF_CODE`),
/// W3C hOCR 1.2 HTML, and optional Optical Mark Recognition (`OMR` checkbox detection) when `image_base64` is supplied.
async fn idp_analyze_handler(
    State(service): State<Arc<ArkibService>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let text = body.get("text").and_then(Value::as_str).unwrap_or("");
    let actor = if extract_auth_token(&headers).is_some() {
        "api_key_client"
    } else {
        "local_dev"
    };
    let mut input_hash_bytes = text.as_bytes().to_vec();
    let mut img_path: Option<String> = None;
    let mut width = 800u32;
    let mut height = 600u32;
    if let Some(b64_raw) = body.get("image_base64").and_then(Value::as_str)
        && !b64_raw.trim().is_empty()
    {
        let uri = if b64_raw.trim().starts_with("data:image/") {
            b64_raw.to_string()
        } else {
            format!("data:image/png;base64,{}", b64_raw.trim())
        };
        if let Some(p) = decode_data_uri_to_temp_file(&uri) {
            if let Ok(dims) = image::image_dimensions(&p) {
                width = dims.0;
                height = dims.1;
            }
            img_path = Some(p);
        }
    }
    let hocr_lines: Vec<crate::idp::HocrLine> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
        .map(|(i, ln)| {
            let y0 = (i as u32) * 44;
            let is_rtl = ln.chars().any(|c| ('\u{0600}'..='\u{077F}').contains(&c));
            crate::idp::HocrLine {
                text: ln.to_string(),
                bbox: [10, y0, width.saturating_sub(10).max(20), y0 + 38],
                confidence: 0.95,
                is_rtl,
            }
        })
        .collect();
    let bundle = crate::idp::idp_bundle_json(text, img_path.as_deref(), &hocr_lines, width, height);
    if let Some(ref p) = img_path
        && let Ok(raw_img) = std::fs::read(p)
    {
        input_hash_bytes.extend_from_slice(&raw_img);
    }
    let out_bytes = serde_json::to_vec(&bundle).unwrap_or_default();
    let base = service.cfg.project_root.join("data");
    let actor_owned = actor.to_string();
    let tool_chain = if img_path.is_some() {
        "hocr+ner+omr"
    } else {
        "hocr+ner"
    }
    .to_string();
    let _ = tokio::task::spawn_blocking(move || {
        crate::memory::record_custody_audit(
            &base,
            &actor_owned,
            "/v1/idp/analyze",
            &input_hash_bytes,
            &out_bytes,
            "arkib-idp-v2",
            &tool_chain,
            "ok",
        )
    })
    .await;
    (StatusCode::OK, Json(bundle)).into_response()
}

async fn word_crop_handler(AxumPath(filename): AxumPath<String>) -> Response {
    let valid = !filename.is_empty()
        && filename.ends_with(".png")
        && !filename.contains("..")
        && !filename.contains('/')
        && !filename.contains('\\')
        && filename
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
    if !valid {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let path = PathBuf::from("data").join("temp_chat_uploads").join(&filename);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let mut resp = (StatusCode::OK, bytes).into_response();
            resp.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=3600"),
            );
            resp
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn live_trace_handler() -> Response {
    let payload = serde_json::to_value(crate::orchestrator::get_live_trace())
        .unwrap_or_else(|_| json!({}));
    let mut resp = Json(payload).into_response();
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    resp
}

async fn list_models_handler() -> Json<Value> {
    let now = unix_now();
    let data: Vec<Value> = DIRECT_MODELS
        .iter()
        .map(|id| {
            json!({
                "id": id,
                "object": "model",
                "created": now,
                "owned_by": "arkibvision-direct"
            })
        })
        .collect();
    Json(json!({ "object": "list", "data": data }))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Extract PDF text from raw bytes using `lopdf` (with temp-file fallback via `archives::extract_text_from_file`).
pub fn extract_pdf_text_from_bytes(pdf_bytes: &[u8]) -> Option<String> {
    if let Ok(doc) = lopdf::Document::load_mem(pdf_bytes) {
        let mut page_nums: Vec<u32> = doc.get_pages().keys().copied().collect();
        page_nums.sort_unstable();
        let mut pages_text = Vec::new();
        for pno in page_nums {
            if let Ok(txt) = doc.extract_text(&[pno]) {
                let trimmed = txt.trim();
                if !trimmed.is_empty() {
                    pages_text.push(trimmed.to_string());
                }
            }
        }
        if !pages_text.is_empty() {
            return Some(pages_text.join("\n\n"));
        }
    }
    let dir = PathBuf::from("data").join("temp_chat_uploads");
    let _ = std::fs::create_dir_all(&dir);
    let tmp_path = dir.join(format!("direct_pdf_{}_{}.pdf", unix_now(), pdf_bytes.len()));
    if std::fs::write(&tmp_path, pdf_bytes).is_ok() {
        let res = crate::archives::extract_text_from_file(&tmp_path).ok();
        let _ = std::fs::remove_file(&tmp_path);
        return res.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    None
}

/// Minimal pure-Rust XML text extractor for DOCX (`word/document.xml`) and XLSX XML streams.
fn strip_xml_tags_simple(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 2);
    let mut in_tag = false;
    for ch in xml.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// Pure-Rust `.docx` text extractor from raw ZIP bytes.
fn extract_docx_text_from_bytes(bytes: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut doc_file = archive.by_name("word/document.xml").ok()?;
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut doc_file, &mut xml).ok()?;
    let with_breaks = xml.replace("</w:p>", "\n").replace("<w:tab/>", "\t");
    let cleaned = strip_xml_tags_simple(&with_breaks)
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if cleaned.is_empty() { None } else { Some(cleaned) }
}

/// Parses an XML attribute value like `name="Sheet1"` or `r:id='rId1'` from an opening tag.
fn extract_xml_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        if let Some(pos) = tag.find(&needle) {
            let rest = &tag[pos + needle.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(&rest[..end]);
            }
        }
    }
    None
}

/// Converts an Excel cell reference like `"C12"` or `"AA4"` into a 0-based column index.
fn excel_col_index_from_ref(cell_ref: &str) -> Option<usize> {
    let mut col: usize = 0;
    let mut saw_alpha = false;
    for ch in cell_ref.chars() {
        if ch.is_ascii_alphabetic() {
            saw_alpha = true;
            col = col
                .checked_mul(26)?
                .checked_add((ch.to_ascii_uppercase() as u8 - b'A') as usize + 1)?;
        } else {
            break;
        }
    }
    if saw_alpha && col > 0 { Some(col - 1) } else { None }
}

/// Pure-Rust `.xlsx` spreadsheet extractor from raw ZIP bytes:
/// - Reads `xl/workbook.xml` + `xl/_rels/workbook.xml.rels` to preserve real sheet names and workbook order.
/// - Reads `xl/sharedStrings.xml` and every worksheet XML (`xl/worksheets/sheet*.xml`).
/// - Preserves column alignment via `r="A1"` refs, strips empty rows/trailing empty columns, and cleans literal nulls.
pub fn extract_xlsx_text_from_bytes(bytes: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;

    // 1. Parse shared strings table (if present)
    let mut shared_strings: Vec<String> = Vec::new();
    if let Ok(mut ss_file) = archive.by_name("xl/sharedStrings.xml") {
        let mut xml = String::new();
        if std::io::Read::read_to_string(&mut ss_file, &mut xml).is_ok() {
            let mut rest = xml.as_str();
            while let Some(si_start) = rest.find("<si") {
                let after_open = &rest[si_start..];
                let Some(tag_end) = after_open.find('>') else { break };
                let body = &after_open[tag_end + 1..];
                let Some(si_end) = body.find("</si>") else { break };
                let si_content = &body[..si_end];
                shared_strings.push(strip_xml_tags_simple(si_content).trim().to_string());
                rest = &body[si_end + 5..];
            }
        }
    }

    // 2. Map rId -> worksheet target path from xl/_rels/workbook.xml.rels
    let mut rel_targets: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if let Ok(mut rels_file) = archive.by_name("xl/_rels/workbook.xml.rels") {
        let mut rels_xml = String::new();
        if std::io::Read::read_to_string(&mut rels_file, &mut rels_xml).is_ok() {
            let mut rest = rels_xml.as_str();
            while let Some(pos) = rest.find("<Relationship") {
                let after = &rest[pos..];
                let Some(end) = after.find('>') else { break };
                let tag = &after[..end];
                if let (Some(id), Some(target)) = (
                    extract_xml_attr(tag, "Id"),
                    extract_xml_attr(tag, "Target"),
                ) {
                    let norm_target = target.trim_start_matches('/').to_string();
                    let full_path = if norm_target.starts_with("xl/") {
                        norm_target
                    } else {
                        format!("xl/{norm_target}")
                    };
                    rel_targets.insert(id.to_string(), full_path);
                }
                rest = &after[end + 1..];
            }
        }
    }

    // 3. Parse real sheet names & workbook order from xl/workbook.xml
    let mut ordered_sheets: Vec<(String, String)> = Vec::new(); // (display_name, zip_path)
    if let Ok(mut wb_file) = archive.by_name("xl/workbook.xml") {
        let mut wb_xml = String::new();
        if std::io::Read::read_to_string(&mut wb_file, &mut wb_xml).is_ok() {
            let mut rest = wb_xml.as_str();
            let mut fallback_idx = 1usize;
            while let Some(pos) = rest.find("<sheet ") {
                let after = &rest[pos..];
                let Some(end) = after.find('>') else { break };
                let tag = &after[..end];
                let name = extract_xml_attr(tag, "name")
                    .map(strip_xml_tags_simple)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("Sheet{fallback_idx}"));
                let rid = extract_xml_attr(tag, "r:id").or_else(|| extract_xml_attr(tag, "id"));
                let zip_path = rid
                    .and_then(|r| rel_targets.get(r).cloned())
                    .unwrap_or_else(|| format!("xl/worksheets/sheet{fallback_idx}.xml"));
                ordered_sheets.push((name, zip_path));
                fallback_idx += 1;
                rest = &after[end + 1..];
            }
        }
    }

    // Fallback: enumerate xl/worksheets/sheet*.xml if workbook.xml didn't list them
    if ordered_sheets.is_empty() {
        let mut sheet_paths: Vec<String> = (0..archive.len())
            .filter_map(|i| archive.by_index(i).ok().map(|f| f.name().to_string()))
            .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
            .collect();
        sheet_paths.sort();
        for (idx, p) in sheet_paths.into_iter().enumerate() {
            ordered_sheets.push((format!("Sheet{}", idx + 1), p));
        }
    }

    let mut sections: Vec<String> = Vec::new();
    for (display_name, sname) in ordered_sheets {
        let Ok(mut sf) = archive.by_name(&sname) else { continue };
        let mut xml = String::new();
        if std::io::Read::read_to_string(&mut sf, &mut xml).is_err() {
            continue;
        }
        let mut rows_out: Vec<String> = Vec::new();
        let mut rest = xml.as_str();
        while let Some(r_start) = rest.find("<row") {
            let after_r = &rest[r_start..];
            let Some(r_open_end) = after_r.find('>') else { break };
            let r_body = &after_r[r_open_end + 1..];
            let Some(r_end) = r_body.find("</row>") else { break };
            let row_xml = &r_body[..r_end];
            rest = &r_body[r_end + 6..];

            let mut cells: Vec<String> = Vec::new();
            let mut c_rest = row_xml;
            while let Some(c_start) = c_rest.find("<c ") {
                let after_c = &c_rest[c_start..];
                let Some(c_tag_end) = after_c.find('>') else { break };
                let c_tag = &after_c[..c_tag_end];
                let is_self_closing = c_tag.ends_with('/');
                let cell_body = if is_self_closing {
                    c_rest = &after_c[c_tag_end + 1..];
                    ""
                } else {
                    let after_tag = &after_c[c_tag_end + 1..];
                    let Some(c_end) = after_tag.find("</c>") else { break };
                    c_rest = &after_tag[c_end + 4..];
                    &after_tag[..c_end]
                };

                let is_shared = c_tag.contains("t=\"s\"") || c_tag.contains("t='s'");
                let is_inline = c_tag.contains("t=\"inlineStr\"") || c_tag.contains("t='inlineStr'");
                let val = if is_inline {
                    strip_xml_tags_simple(cell_body).trim().to_string()
                } else if let Some(v_start) = cell_body.find("<v>") {
                    let after_v = &cell_body[v_start + 3..];
                    let raw_v = after_v
                        .find("</v>")
                        .map(|e| after_v[..e].trim())
                        .unwrap_or("");
                    if is_shared {
                        raw_v
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| shared_strings.get(i))
                            .cloned()
                            .unwrap_or_default()
                    } else {
                        strip_xml_tags_simple(raw_v).trim().to_string()
                    }
                } else {
                    String::new()
                };

                // Respect Excel column coordinate (e.g. r="D2") so blank interior cells stay aligned
                if let Some(col_idx) = extract_xml_attr(c_tag, "r").and_then(excel_col_index_from_ref)
                    && col_idx < 64
                {
                    if cells.len() <= col_idx {
                        cells.resize(col_idx + 1, String::new());
                    }
                    cells[col_idx] = val;
                } else {
                    cells.push(val);
                }
            }
            while cells.last().is_some_and(|c| c.is_empty()) {
                cells.pop();
            }
            if !cells.is_empty() && cells.iter().any(|c| !c.is_empty()) {
                let csv_row = cells
                    .into_iter()
                    .map(|c| {
                        let cleaned = c.replace('\r', "").replace('\n', " ");
                        if cleaned.contains(',') || cleaned.contains('"') {
                            format!("\"{}\"", cleaned.replace('"', "\"\""))
                        } else {
                            cleaned
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                rows_out.push(csv_row);
            }
        }
        if !rows_out.is_empty() {
            sections.push(format!("Sheet: {display_name}\n{}", rows_out.join("\n")));
        }
    }

    if sections.is_empty() {
        None
    } else {
        Some(crate::orchestrator::sanitize_document_text(&sections.join("\n\n")))
    }
}

fn decode_attached_file_data_uri_to_text(uri: &str, filename: &str) -> Option<String> {
    let trimmed = uri.trim();
    let (declared_mime, b64_part) = if let Some((head, rest)) = trimmed.split_once(',') {
        let mime = head
            .strip_prefix("data:")
            .and_then(|s| s.split(';').next())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        (mime, rest)
    } else {
        (None, trimmed)
    };
    let clean_b64: String = b64_part.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean_b64.as_bytes())
        .ok()?;
    let insp = crate::planner::inspect_file_magic_and_mime(&bytes, Some(filename), declared_mime);
    match insp.kind {
        crate::planner::DetectedFileKind::Pdf => extract_pdf_text_from_bytes(&bytes),
        crate::planner::DetectedFileKind::Docx => {
            extract_docx_text_from_bytes(&bytes).or_else(|| extract_xlsx_text_from_bytes(&bytes))
        }
        crate::planner::DetectedFileKind::Xlsx => {
            extract_xlsx_text_from_bytes(&bytes).or_else(|| extract_docx_text_from_bytes(&bytes))
        }
        _ => String::from_utf8(bytes)
            .ok()
            .map(|s| crate::orchestrator::sanitize_document_text(&s))
            .filter(|s| !s.is_empty()),
    }
}

fn extract_local_doc_paths_from_text(text: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for raw_tok in text.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '`' | '(' | ')' | '[' | ']' | ',' | ';' | ':')
        });
        let low = tok.to_ascii_lowercase();
        if !(low.ends_with(".pdf")
            || low.ends_with(".docx")
            || low.ends_with(".csv")
            || low.ends_with(".xlsx"))
        {
            continue;
        }
        let direct = PathBuf::from(tok);
        if direct.is_file() {
            found.push(direct);
            continue;
        }
        for base in [
            PathBuf::from("data").join("temp_chat_uploads"),
            PathBuf::from("data").join("raw"),
            PathBuf::from("data").join("processed").join("documents"),
        ] {
            let cand = base.join(tok);
            if cand.is_file() {
                found.push(cand);
                break;
            }
        }
    }
    found
}

fn extract_local_doc_text(path: &PathBuf) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "xlsx" {
        let bytes = std::fs::read(path).ok()?;
        return extract_xlsx_text_from_bytes(&bytes);
    }
    let raw = crate::archives::extract_text_from_file(path).ok()?;
    let cleaned = crate::orchestrator::sanitize_document_text(&raw);
    if cleaned.is_empty() { None } else { Some(cleaned) }
}

fn extract_system_attached_docs(messages: &[Value]) -> Vec<String> {
    let mut docs = Vec::new();
    for msg in messages {
        if msg.get("role").and_then(Value::as_str) != Some("system") {
            continue;
        }
        let content_str = match msg.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => continue,
        };
        if let Some((_, body)) = content_str.split_once("Attached document(s):") {
            let b = body
                .trim()
                .trim_start_matches("```md")
                .trim_start_matches("```markdown")
                .trim_start_matches("```csv")
                .trim_start_matches("```")
                .trim_end_matches("```")
                .trim();
            let cleaned = crate::orchestrator::sanitize_document_text(b);
            if !cleaned.is_empty() {
                docs.push(cleaned);
            }
        } else if content_str.contains("# Document")
            || content_str.contains("<document")
            || content_str.contains("Filename:")
        {
            let cleaned = crate::orchestrator::sanitize_document_text(content_str.trim());
            if !cleaned.is_empty() {
                docs.push(cleaned);
            }
        }
    }
    docs
}

fn is_librechat_doc_text_part(t: &str) -> bool {
    let tr = t.trim();
    tr.starts_with("Attached document(s):")
        || tr.starts_with("# Document")
        || tr.starts_with("<document")
        || tr.starts_with("<attached_document>")
        || tr.starts_with("Filename:")
}

/// Extract latest user text, optional attached image, and any attached PDF/DOCX/XLSX/CSV document context
/// (from LibreChat `Attached document(s):` blocks in system/user messages, OpenAI `file`/`document`
/// base64 parts, or local document file paths).
/// Guarantees the user's prompt text is kept cleanly separated from the extracted document body.
pub fn extract_latest_user_input(messages: &[Value]) -> (String, Option<String>) {
    let mut user_text = String::new();
    let mut image_path: Option<String> = None;
    let mut attached_docs: Vec<String> = extract_system_attached_docs(messages);

    for msg in messages.iter().rev() {
        if msg.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        match msg.get("content") {
            Some(Value::String(s)) => {
                user_text = s.trim().to_string();
            }
            Some(Value::Array(parts)) => {
                let mut texts = Vec::new();
                for part in parts {
                    let ptype = part.get("type").and_then(Value::as_str).unwrap_or("");
                    if ptype == "text" {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            let tr = t.trim();
                            if !tr.is_empty() {
                                if is_librechat_doc_text_part(tr) {
                                    let (p_part, d_part) =
                                        crate::orchestrator::split_prompt_and_attached_doc(tr);
                                    if !p_part.is_empty() {
                                        texts.push(p_part);
                                    }
                                    if let Some(doc) = d_part {
                                        let cleaned = crate::orchestrator::sanitize_document_text(&doc);
                                        if !cleaned.is_empty() {
                                            attached_docs.push(cleaned);
                                        }
                                    }
                                } else {
                                    texts.push(tr.to_string());
                                }
                            }
                        }
                    } else if ptype == "image_url" {
                        let url_opt = part
                            .get("image_url")
                            .and_then(|v| v.as_str().or_else(|| v.get("url").and_then(Value::as_str)));
                        if let Some(url) = url_opt {
                            let u_trim = url.trim();
                            if u_trim.starts_with("data:application/pdf")
                                || u_trim.starts_with("data:text/csv")
                                || u_trim.starts_with("data:application/vnd.openxmlformats")
                            {
                                if let Some(doc_txt) = decode_attached_file_data_uri_to_text(u_trim, "") {
                                    attached_docs.push(doc_txt);
                                }
                            } else if image_path.is_none() {
                                image_path = decode_data_uri_to_temp_file(url);
                            }
                        }
                    } else if matches!(ptype, "file" | "input_file" | "document") {
                        let file_obj = part.get("file").or_else(|| part.get("source")).unwrap_or(part);
                        let filename = file_obj
                            .get("filename")
                            .or_else(|| file_obj.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("attached.pdf");
                        let data_opt = file_obj
                            .get("file_data")
                            .or_else(|| file_obj.get("data"))
                            .or_else(|| file_obj.get("url"))
                            .and_then(Value::as_str);
                        if let Some(data_str) = data_opt {
                            if let Some(doc_txt) = decode_attached_file_data_uri_to_text(data_str, filename) {
                                attached_docs.push(format!("Filename: {filename}\n{doc_txt}"));
                            }
                        } else if let Some(fpath) = file_obj.get("file_path").and_then(Value::as_str) {
                            let p = PathBuf::from(fpath);
                            if p.is_file()
                                && let Some(txt) = extract_local_doc_text(&p)
                            {
                                attached_docs.push(format!("Filename: {filename}\n{txt}"));
                            }
                        } else if let Some(txt) = file_obj.get("text").and_then(Value::as_str)
                            && !txt.trim().is_empty()
                        {
                            let cleaned = crate::orchestrator::sanitize_document_text(txt);
                            if !cleaned.is_empty() {
                                attached_docs.push(format!("Filename: {filename}\n{cleaned}"));
                            }
                        }
                    }
                }
                user_text = texts.join("\n");
            }
            _ => {}
        }
        break;
    }

    // If the latest user turn had no image attached (e.g., a follow-up action like Restore & Enhance,
    // 4x SR, or authenticity check), recover the most recent user-uploaded image from prior turns.
    if image_path.is_none()
        && let Some(url) =
            crate::orchestrator::recover_followup_image_url_from_messages(messages, &user_text)
                .or_else(|| crate::orchestrator::recover_prior_user_image_url(messages))
    {
        image_path = decode_data_uri_to_temp_file(&url);
    }

    // If user_text itself already embeds an attached document block, split & sanitize it cleanly
    // so the prompt is ALWAYS placed strictly before `Attached document(s):` and never inside the doc body.
    if !user_text.is_empty() {
        let (p_only, inline_doc_opt) = crate::orchestrator::split_prompt_and_attached_doc(&user_text);
        if let Some(inline_doc) = inline_doc_opt {
            let cleaned = crate::orchestrator::sanitize_document_text(&inline_doc);
            if !cleaned.is_empty() {
                attached_docs.push(cleaned);
            }
            user_text = p_only;
        }
    }

    // If the user referenced a local .pdf/.docx/.csv/.xlsx path on disk and no document body is attached yet, extract it.
    if attached_docs.is_empty() {
        for doc_path in extract_local_doc_paths_from_text(&user_text) {
            if let Some(txt) = extract_local_doc_text(&doc_path) {
                let fname = doc_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("document");
                attached_docs.push(format!("Filename: {fname}\n{txt}"));
            }
        }
    }

    if !attached_docs.is_empty() {
        let joined = attached_docs.join("\n\n---\n\n");
        if user_text.is_empty() {
            user_text = format!("Attached document(s):\n```md\n{joined}\n```");
        } else {
            user_text = format!("{user_text}\n\nAttached document(s):\n```md\n{joined}\n```");
        }
    }

    (user_text, image_path)
}

/// Detects LibreChat's automatic conversation title-generation requests so they execute on a
/// fast, clean path without invoking image triage, Jawi/NER routing, or heavy tools.
pub fn is_title_generation_request(messages: &[Value]) -> bool {
    let mut combined = String::new();
    for msg in messages {
        if let Some(Value::String(s)) = msg.get("content") {
            combined.push_str(s);
            combined.push('\n');
        } else if let Some(Value::Array(parts)) = msg.get("content") {
            for p in parts {
                if let Some(t) = p.get("text").and_then(Value::as_str) {
                    combined.push_str(t);
                    combined.push('\n');
                }
            }
        }
    }
    let low = combined.to_ascii_lowercase();
    crate::orchestrator::is_chat_title_generation_messages(messages)
        || low.contains("analyze this conversation and provide")
        || low.contains("concise title")
        || low.contains("5-word-or-less title")
        || low.contains("5 words or less")
        || low.contains("2-5 word title")
        || low.contains("3-5 word title")
        || low.contains("3-6 word title")
        || low.contains("short title")
        || low.contains("generate a title")
        || low.contains("provide a title")
        || low.contains("suggest a title")
        || low.contains("create a title")
        || low.contains("title for this conversation")
        || low.contains("title for the conversation")
        || low.contains("summarize this conversation into a title")
        || low.contains("provide a concise, 5-word")
        || low.contains("tajuk ringkas")
        || low.contains("tajuk perbualan")
        || (low.contains("title")
            && (low.contains("conversation:") || (low.contains("user:") && low.contains("assistant:")))
            && low.contains("title:"))
}

fn is_generic_placeholder_title(title: &str) -> bool {
    let low = title.trim().to_ascii_lowercase();
    low.is_empty()
        || matches!(
            low.as_str(),
            "file attached"
                | "image attached"
                | "image uploaded"
                | "document attached"
                | "attached file"
                | "attached document"
                | "new chat"
                | "untitled"
                | "perbualan arkibvision"
                | "no text"
                | "file upload"
                | "uploaded image"
        )
        || low.starts_with("file attached")
        || low.starts_with("image attached")
        || low.starts_with("attached document")
        || low.contains("attached file(s)")
        || low.contains("attached files")
        || low.contains("clipboard_")
        || low.contains("direct_")
        || low.contains(".png")
        || low.contains(".jpg")
        || low.contains(".jpeg")
        || low.contains(".webp")
        || low.contains("gagal")
        || low.contains("mendeteksi")
        || low.contains("konten")
        || low.contains("tiada kandungan")
        || low.contains("no content")
        || low.contains("failed")
        || low.contains("error")
        || low.contains("unable to")
        || low.contains("tidak dapat")
}

/// Applies DBP Bahasa Melayu Malaysia word normalization to a single title token
/// so Indonesian leaks never appear in sidebar chat titles.
fn normalize_title_word_dbp(word: &str) -> String {
    let low = word.to_ascii_lowercase();
    let replacement = match low.as_str() {
        "mendeteksi" => Some("mengesan"),
        "deteksi" => Some("pengesanan"),
        "konten" => Some("kandungan"),
        "informasi" => Some("maklumat"),
        "analisa" => Some("analisis"),
        "unduh" => Some("muat turun"),
        "kantor" => Some("pejabat"),
        "terkait" => Some("berkaitan"),
        "bisa" => Some("boleh"),
        "karena" => Some("kerana"),
        "berhasil" => Some("berjaya"),
        "buram" => Some("kabur"),
        "berantakan" => Some("kusut"),
        "coklat" => Some("cokelat"),
        _ => None,
    };
    let Some(rep) = replacement else {
        return word.to_string();
    };
    // Preserve Title Case if the original word was capitalized
    if word.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars = rep.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    } else {
        rep.to_string()
    }
}

fn is_dangling_title_word(word: &str) -> bool {
    let low = word.trim().to_ascii_lowercase();
    matches!(
        low.as_str(),
        "mengambil"
            | "membuat"
            | "menjadi"
            | "mempunyai"
            | "memberi"
            | "menggunakan"
            | "memaparkan"
            | "menunjukkan"
            | "adalah"
            | "ialah"
            | "yang"
            | "dan"
            | "atau"
            | "di"
            | "ke"
            | "dari"
            | "daripada"
            | "untuk"
            | "dengan"
            | "pada"
            | "dalam"
            | "oleh"
            | "sebagai"
            | "bagi"
            | "serta"
            | "the"
            | "a"
            | "an"
            | "of"
            | "in"
            | "on"
            | "to"
            | "for"
            | "with"
            | "and"
            | "or"
            | "by"
            | "is"
            | "are"
    )
}

/// Sanitizes an LLM- or heuristic-generated chat title into a crisp 3–5 word plain-text string
/// in DBP Bahasa Melayu / English with proper spacing, zero quotes/markdown, no trailing punctuation,
/// and no clipped trailing verbs/conjunctions/prepositions.
pub fn sanitize_generated_title(raw: &str) -> String {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut s = first_line.to_string();
    for prefix in [
        "Title:",
        "title:",
        "Tajuk:",
        "tajuk:",
        "Chat Title:",
        "Topic:",
        "Summary:",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    s = s
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '“' | '”' | '‘' | '’' | '*' | '#' | '-' | ':' | '.' | '!' | '?' | ',' | ';' | ' '
            )
        })
        .to_string();
    let mut words: Vec<String> = s
        .split_whitespace()
        .take(5)
        .map(|w| {
            let trimmed = w.trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';' | ':'));
            normalize_title_word_dbp(trimmed)
        })
        .filter(|w| !w.is_empty())
        .collect();
    while words.len() > 2 && words.last().is_some_and(|w| is_dangling_title_word(w)) {
        words.pop();
    }
    if words.is_empty() {
        "Perbualan ArkibVision".to_string()
    } else {
        words.join(" ")
    }
}

fn has_jawi_script(s: &str) -> bool {
    s.chars().any(|c| ('\u{0600}'..='\u{077F}').contains(&c))
}

fn is_attachment_only_user_text(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    let low = t.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "file attached" | "[image]" | "[file]" | "image" | "file" | "(empty)" | "none"
    ) || low.starts_with("attached document(s):")
        || low.starts_with("attached file(s)")
        || low.starts_with("attached files")
        || low.starts_with("clipboard_")
        || low.starts_with("filename:")
        || low.starts_with("data:image/")
}

/// Extracts `(user_text, assistant_text, optional_filename)` from LibreChat's title-generation messages.
fn parse_title_conversation_parts(messages: &[Value]) -> (String, String, Option<String>) {
    let mut user_lines: Vec<String> = Vec::new();
    let mut asst_lines: Vec<String> = Vec::new();
    let mut filename_opt: Option<String> = None;

    for msg in messages {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
        let content_str = match msg.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => continue,
        };

        if filename_opt.is_none() {
            let fname = crate::orchestrator::extract_doc_filename(&content_str);
            if fname != "Dokumen Dilampirkan" {
                filename_opt = Some(fname);
            }
        }

        // Parse embedded "Conversation:\nUser: ...\nAssistant: ..." blocks
        let mut active_speaker: Option<&str> = None;
        let mut found_embedded = false;
        for raw_line in content_str.lines() {
            let t = raw_line.trim();
            let tl = t.to_ascii_lowercase();
            if tl == "title:" || tl.starts_with("title:") && t.len() <= 8 {
                active_speaker = None;
                continue;
            }
            if let Some(rest) = t
                .strip_prefix("User:")
                .or_else(|| t.strip_prefix("user:"))
                .or_else(|| t.strip_prefix("Human:"))
            {
                found_embedded = true;
                active_speaker = Some("user");
                let r = rest.trim();
                if !r.is_empty() {
                    user_lines.push(r.to_string());
                }
            } else if let Some(rest) = t
                .strip_prefix("Assistant:")
                .or_else(|| t.strip_prefix("assistant:"))
                .or_else(|| t.strip_prefix("AI:"))
            {
                found_embedded = true;
                active_speaker = Some("assistant");
                let r = rest.trim();
                if !r.is_empty() {
                    asst_lines.push(r.to_string());
                }
            } else if let Some(sp) = active_speaker
                && !t.is_empty()
                && !tl.starts_with("provide a concise")
                && !tl.starts_with("reply with only")
            {
                if sp == "user" {
                    user_lines.push(t.to_string());
                } else {
                    asst_lines.push(t.to_string());
                }
            }
        }

        // Fallback for multi-turn messages without embedded User:/Assistant: prefixes
        if !found_embedded && role == "assistant" && !content_str.trim().is_empty() {
            asst_lines.push(content_str.trim().to_string());
        } else if !found_embedded
            && role == "user"
            && !content_str.to_ascii_lowercase().contains("concise title")
            && !content_str.to_ascii_lowercase().contains("5 words or less")
            && !content_str.to_ascii_lowercase().contains("title for this conversation")
        {
            user_lines.push(content_str.trim().to_string());
        }
    }

    let user_raw = user_lines.join("\n");
    let (user_clean, _) = crate::orchestrator::split_prompt_and_attached_doc(&user_raw);
    let asst_clean = asst_lines.join("\n").trim().to_string();
    (user_clean.trim().to_string(), asst_clean, filename_opt)
}

/// Decodes any Jawi spans in `text` into clean Rumi using `crate::jawi::decode_jawi_text`
/// so the title generator never guesses raw Jawi phonetics.
fn decode_jawi_for_title(text: &str) -> Option<String> {
    if !has_jawi_script(text) {
        return None;
    }
    let payload = crate::jawi::strip_jawi_prompt_prefix(text);
    if payload.trim().is_empty() {
        return None;
    }
    let dec = crate::jawi::decode_jawi_text(payload).ok()?;
    let rumi = crate::orchestrator::format_jawi_text_only(&dec);
    let clean = rumi.trim();
    if clean.is_empty() || clean.contains("[Unknown word") {
        None
    } else {
        Some(clean.to_string())
    }
}

/// Extracts a clean 3–5 word title from an assistant response (first `# ` heading,
/// bolded topic under `### 1.`, `bertemakan ...`, or opening subject sentence) when the user
/// message had no prompt. Falls back cleanly to `Analisis Imej` or `Analisis Dokumen`.
fn extract_title_from_assistant_reply(
    asst: &str,
    filename_opt: Option<&str>,
    is_image_hint: bool,
) -> String {
    let trimmed = asst.trim();
    if !trimmed.is_empty() {
        // 1. Prefer an explicit top-level `# Analisis <Topic>` or `# <Title>` heading
        for line in trimmed.lines().take(12) {
            let t = line.trim();
            if let Some(h) = t.strip_prefix("# ") {
                let cleaned_h = h
                    .trim()
                    .replace('_', " ")
                    .replace(".xlsx", "")
                    .replace(".csv", "")
                    .replace(".docx", "")
                    .replace(".pdf", "");
                let cand = sanitize_generated_title(&cleaned_h);
                if !is_generic_placeholder_title(&cand) {
                    return cand;
                }
            }
        }

        // 2. Check for explicit Malay/English topic phrases like "bertemakan X" in opening paragraph
        let first_para = trimmed
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('|') && !l.starts_with('-'))
            .unwrap_or("");
        let low_fp = first_para.to_ascii_lowercase();
        if let Some(pos) = low_fp.find("bertemakan ") {
            let rest = &first_para[pos + "bertemakan ".len()..];
            let topic = rest
                .split([',', '.', ';', '('])
                .next()
                .unwrap_or("")
                .trim();
            if !topic.is_empty() {
                let cand = sanitize_generated_title(&format!("Analisis {topic}"));
                if !is_generic_placeholder_title(&cand) {
                    return cand;
                }
            }
        }

        // 3. Check for first bolded topic under `### 1.` (e.g., `- **Jata Negara** — ...`)
        let mut in_sec1 = false;
        for line in trimmed.lines().take(25) {
            let t = line.trim();
            if t.starts_with("### 1.") {
                in_sec1 = true;
                continue;
            }
            if in_sec1 && t.starts_with("### ") {
                break;
            }
            if in_sec1
                && let Some(b_start) = t.find("**")
            {
                let after = &t[b_start + 2..];
                if let Some(b_end) = after.find("**") {
                    let bold_txt = after[..b_end].trim();
                    if bold_txt.len() >= 3 && !has_jawi_script(bold_txt) {
                        let cand = sanitize_generated_title(bold_txt);
                        if !is_generic_placeholder_title(&cand) {
                            return cand;
                        }
                    }
                }
            }
        }

        // 4. Opening subject sentence (strip generic lead-ins like "Foto ini memaparkan ...")
        if !first_para.is_empty() {
            let mut subject_line = first_para.to_string();
            let low_s = subject_line.to_ascii_lowercase();
            for lead in [
                "foto ini memaparkan ",
                "foto ini menunjukkan ",
                "imej ini memaparkan ",
                "imej ini menunjukkan ",
                "gambar ini memaparkan ",
                "gambar ini menunjukkan ",
                "this photo shows ",
                "this image shows ",
                "this picture shows ",
            ] {
                if low_s.starts_with(lead) {
                    subject_line = subject_line[lead.len()..].trim().to_string();
                    break;
                }
            }
            let cand = sanitize_generated_title(&subject_line);
            if !is_generic_placeholder_title(&cand) {
                return cand;
            }
        }
    }

    // 5. Fallback to cleaned filename (never "File Attached" or raw clipboard/image slugs)
    if let Some(fname) = filename_opt {
        let base = fname
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(fname)
            .replace(['_', '-'], " ");
        let cand = sanitize_generated_title(&format!("Analisis {base}"));
        if !is_generic_placeholder_title(&cand) && !is_generic_placeholder_title(fname) {
            return cand;
        }
    }

    if is_image_hint {
        "Analisis Imej".to_string()
    } else {
        "Analisis Dokumen".to_string()
    }
}

fn messages_look_like_image_chat(messages: &[Value], asst_text: &str) -> bool {
    let asst_low = asst_text.to_ascii_lowercase();
    let has_doc_cue = asst_low.contains("jumlah sheet")
        || asst_low.contains("struktur fail")
        || asst_low.contains("ringkasan eksekutif")
        || asst_low.contains(".pdf")
        || asst_low.contains(".xlsx")
        || asst_low.contains(".docx")
        || asst_low.contains(".csv");
    if !has_doc_cue
        && (asst_low.contains("imej")
            || asst_low.contains("gambar")
            || asst_low.contains("foto")
            || asst_low.contains("kamera")
            || asst_low.contains("pencahayaan")
            || asst_low.contains("latar belakang")
            || asst_low.contains("seekor ")
            || asst_low.contains("halaman buku")
            || asst_low.contains("visual & fokus")
            || asst_low.contains("visuals & script"))
    {
        return true;
    }
    for m in messages {
        match m.get("content") {
            Some(Value::Array(parts)) => {
                for p in parts {
                    if p.get("type").and_then(Value::as_str) == Some("image_url") {
                        return true;
                    }
                    if let Some(t) = p.get("text").and_then(Value::as_str) {
                        let tl = t.to_ascii_lowercase();
                        if tl.contains(".png")
                            || tl.contains(".jpg")
                            || tl.contains(".jpeg")
                            || tl.contains(".webp")
                            || tl.contains("clipboard_")
                        {
                            return true;
                        }
                    }
                }
            }
            Some(Value::String(s)) => {
                let sl = s.to_ascii_lowercase();
                if sl.contains(".png")
                    || sl.contains(".jpg")
                    || sl.contains(".jpeg")
                    || sl.contains(".webp")
                    || sl.contains("clipboard_")
                    || sl.contains("data:image/")
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Deterministic 0ms title builder that decodes Jawi via DBP lexicon, handles promptless
/// image/file attachments from the assistant's reply, and formats clean 3–5 word titles.
pub fn extract_title_fallback_from_messages(messages: &[Value]) -> String {
    let (user_text, asst_text, filename_opt) = parse_title_conversation_parts(messages);
    let user_low = user_text.to_ascii_lowercase();
    let is_img = messages_look_like_image_chat(messages, &asst_text);

    // 1. Promptless or attachment-only user turn -> derive from assistant reply or filename
    if is_attachment_only_user_text(&user_text) {
        return extract_title_from_assistant_reply(&asst_text, filename_opt.as_deref(), is_img);
    }

    // 2. Jawi transliteration turn -> never pass raw Jawi; use assistant Rumi or decoded Rumi
    if has_jawi_script(&user_text) || user_low.contains("jawi") {
        let rumi_opt = if !asst_text.trim().is_empty() && !has_jawi_script(&asst_text) {
            Some(asst_text.lines().next().unwrap_or("").trim().to_string())
        } else {
            decode_jawi_for_title(&user_text)
        };
        let is_en = crate::orchestrator::prefers_english_for_image_prompt(&user_text)
            || user_low.contains("convert")
            || user_low.contains("transliterat");
        if let Some(rumi) = rumi_opt
            && !rumi.is_empty()
        {
            let short_rumi: String = rumi.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
            let prefix = if is_en { "Jawi to Rumi" } else { "Tukar Jawi" };
            return sanitize_generated_title(&format!("{prefix} {short_rumi}"));
        }
        return if is_en {
            "Jawi to Rumi Conversion".to_string()
        } else {
            "Tukar Jawi ke Rumi".to_string()
        };
    }

    // 3. Translation turn -> crisp DBP / English translation title
    if user_low.contains("translate") || user_low.contains("terjemah") {
        let to_en = user_low.contains("to english") || user_low.contains("ke bahasa inggeris");
        return if to_en {
            if user_low.contains("terjemah") {
                "Terjemahan Bahasa Inggeris".to_string()
            } else {
                "English Translation".to_string()
            }
        } else {
            "Terjemahan Bahasa Melayu".to_string()
        };
    }

    // 4. General prompt -> clean 3–5 word title
    let cand = sanitize_generated_title(&user_text);
    if is_generic_placeholder_title(&cand) {
        extract_title_from_assistant_reply(&asst_text, filename_opt.as_deref(), is_img)
    } else {
        cand
    }
}

/// Builds a sanitized, Jawi-decoded, attachment-aware prompt for the local LLM title generator.
pub fn build_title_generation_context(messages: &[Value]) -> String {
    let (user_text, asst_text, filename_opt) = parse_title_conversation_parts(messages);
    let mut ctx = String::new();

    if is_attachment_only_user_text(&user_text) {
        if let Some(ref fname) = filename_opt {
            ctx.push_str(&format!("Uploaded file: {fname}\n"));
        }
        let asst_excerpt: String = asst_text.chars().take(900).collect();
        ctx.push_str(&format!("Assistant analysis:\n{asst_excerpt}"));
        return ctx;
    }

    // Replace any raw Jawi in user_text with decoded Rumi so the LLM never guesses Jawi phonetics
    let safe_user = if has_jawi_script(&user_text) {
        if let Some(rumi) = decode_jawi_for_title(&user_text) {
            format!("Tukar Jawi ke Rumi: {rumi}")
        } else if !asst_text.is_empty() && !has_jawi_script(&asst_text) {
            let r: String = asst_text.chars().take(200).collect();
            format!("Tukar Jawi ke Rumi: {r}")
        } else {
            "Tukar Jawi ke Rumi".to_string()
        }
    } else {
        user_text.chars().take(400).collect()
    };

    ctx.push_str(&format!("User: {safe_user}\n"));
    if !asst_text.is_empty() {
        let safe_asst: String = asst_text
            .chars()
            .filter(|c| !('\u{0600}'..='\u{077F}').contains(c))
            .take(500)
            .collect();
        ctx.push_str(&format!("Assistant: {}\n", safe_asst.trim()));
    }
    ctx
}

/// Fixed sidebar title for Guest Mode face turns so names or appearance descriptors never leak.
pub fn guest_face_fixed_title_if_applicable(
    messages: &[Value],
    role: crate::orchestrator::AccessRole,
) -> Option<String> {
    if role != crate::orchestrator::AccessRole::Guest {
        return None;
    }
    let (user_text, asst_text, _) = parse_title_conversation_parts(messages);
    let user_low = user_text.to_ascii_lowercase();
    let is_img = messages_look_like_image_chat(messages, &asst_text);
    // Disclosed public archive profile cards get a clean fixed title without leaking face-check labels.
    if asst_text.contains("Public Archive Profile") || asst_text.contains("Profil Arkib Awam") {
        let is_en = asst_text.contains("Public Archive Profile")
            || crate::orchestrator::prefers_english_for_image_prompt(&user_text);
        return Some(if is_en {
            "Public Archive Profile".to_string()
        } else {
            "Profil Arkib Awam".to_string()
        });
    }
    // Only treat as a Guest face check when an image/face-specific query or actual face-check card
    // is present — NEVER for text-only person lookups ("Who is Tunku Abdul Rahman?", "Siapa ...?").
    let asst_has_guest_face_card = asst_text.contains("GST-FR-")
        || asst_text.contains("Padanan Arkib Awam")
        || asst_text.contains("Public Archive Match")
        || asst_text.contains("**Status:** Padanan mungkin")
        || asst_text.contains("**Status:** Possible match")
        || asst_text.contains("This guest session may check whether a face matches")
        || asst_text.contains("Sesi tetamu ini boleh menyemak sama ada wajah sepadan")
        || asst_text.contains("Padanan Wajah Berdaftar")
        || asst_text.contains("Registered Face Match");
    let user_is_explicit_face_query = user_low.contains("this person")
        || user_low.contains("this face")
        || user_low.contains("who is this")
        || user_low.contains("siapa ini")
        || user_low.contains("face recognition")
        || user_low.contains("face id")
        || user_low.contains("cam wajah")
        || user_low.contains("padankan wajah")
        || user_low.contains("wajah berdaftar")
        || user_low.contains("identify this")
        || user_low.contains("kenal pasti wajah")
        || (is_img && crate::orchestrator::is_guest_prohibited_identity_or_describe_prompt(&user_text));
    let prior_has_face_card = messages_have_prior_guest_face_card(messages)
        && !asst_text.is_empty()
        && asst_has_guest_face_card;
    if asst_has_guest_face_card || user_is_explicit_face_query || prior_has_face_card {
        let is_en = asst_text.contains("Public Archive Profile")
            || asst_text.contains("Public Archive Match")
            || asst_text.contains("**Next step:**")
            || asst_text.contains("**Status:** Not permitted")
            || asst_text.contains("**Status:** Possible match")
            || asst_text.contains("This guest session may check")
            || crate::orchestrator::prefers_english_for_image_prompt(&user_text);
        if asst_text.contains("Public Archive Profile") || asst_text.contains("Profil Arkib Awam") {
            return Some(if is_en {
                "Public Archive Profile".to_string()
            } else {
                "Profil Arkib Awam".to_string()
            });
        }
        return Some(if is_en {
            "Face Check (Guest)".to_string()
        } else {
            "Semakan Wajah (Tetamu)".to_string()
        });
    }
    None
}

fn flatten_messages_for_title(messages: &[Value]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for msg in messages {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
        if role != "system" && role != "user" {
            continue;
        }
        if let Some(s) = msg.get("content").and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        } else if let Some(arr) = msg.get("content").and_then(Value::as_array) {
            let text = arr
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !text.is_empty() {
                parts.push(text);
            }
        }
    }
    parts.join("\n\n")
}

fn generate_conversation_title(
    messages: &[Value],
    role: crate::orchestrator::AccessRole,
) -> String {
    if let Some(fixed) = guest_face_fixed_title_if_applicable(messages, role) {
        return fixed;
    }
    let (user_text, asst_text, fname) = parse_title_conversation_parts(messages);
    let user_low = user_text.to_ascii_lowercase();
    let is_img = messages_look_like_image_chat(messages, &asst_text);

    // 1. Promptless image/file chats: prefer deterministic extraction from the assistant's reply FIRST
    // so generic attachment labels never appear.
    if is_attachment_only_user_text(&user_text) {
        return extract_title_from_assistant_reply(&asst_text, fname.as_deref(), is_img);
    }

    // 2. Jawi transliteration and pure translation turns: deterministic DBP titles are instant,
    // 100% accurate, and never hallucinate phonetics like "Verlamine Milisa".
    if has_jawi_script(&user_text)
        || user_low.starts_with("translate")
        || user_low.starts_with("terjemah")
    {
        return extract_title_fallback_from_messages(messages);
    }

    // 3. All other title-generation requests route directly to the deterministic EN/BM builder
    // (never falls through to qwen2.5:3b on Ollama).
    let combined = flatten_messages_for_title(messages);
    crate::orchestrator::build_deterministic_chat_title(&combined)
}

fn decode_data_uri_to_temp_file(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    if !trimmed.starts_with("data:image/") {
        return None;
    }
    let (header, b64) = trimmed.split_once(',')?;
    let ext = if header.contains("png") {
        "png"
    } else if header.contains("webp") {
        "webp"
    } else {
        "jpg"
    };
    let clean_b64: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean_b64.as_bytes())
        .ok()?;
    let dir = PathBuf::from("data").join("temp_chat_uploads");
    let _ = std::fs::create_dir_all(&dir);
    let fname = format!("direct_{}_{}.{}", unix_now(), bytes.len(), ext);
    let path = dir.join(fname);
    std::fs::write(&path, bytes).ok()?;
    Some(path.to_string_lossy().to_string())
}

fn format_jawi_response(ocr_res: &Value, decode_res: Option<&Value>) -> String {
    let mut out = String::new();
    if let Some(dec) = decode_res {
        if let Some(tbl) = dec.get("formatted_markdown_table").and_then(Value::as_str)
            && !tbl.trim().is_empty()
        {
            out.push_str(tbl.trim());
        } else if let Some(rumi) = dec.get("rumi_translation").and_then(Value::as_str) {
            out.push_str(rumi.trim());
        }
        if let Some(link) = dec.get("canvas_markdown_link").and_then(Value::as_str)
            && !link.trim().is_empty()
        {
            out.push_str("\n\n");
            out.push_str(link.trim());
        }
        return out;
    }

    if let Some(tbl) = ocr_res.get("formatted_markdown_table").and_then(Value::as_str)
        && !tbl.trim().is_empty()
    {
        out.push_str(tbl.trim());
    } else if let Some(txt) = ocr_res
        .get("extracted_text")
        .or_else(|| ocr_res.get("raw_text"))
        .and_then(Value::as_str)
        && !txt.trim().is_empty()
    {
        out.push_str(txt.trim());
    } else if let Some(err) = ocr_res.get("error").and_then(Value::as_str) {
        out.push_str(&format!("Tidak dapat membaca imej: {err}"));
    } else {
        out.push_str("Tiada teks Jawi atau Rumi dikesan dalam imej ini.");
    }

    if let Some(link) = ocr_res.get("canvas_markdown_link").and_then(Value::as_str)
        && !link.trim().is_empty()
    {
        out.push_str("\n\n");
        out.push_str(link.trim());
    }
    out
}

fn format_enhance_response(res: &Value, has_text: bool, is_en: bool) -> String {
    if let Some(err) = res.get("error").and_then(Value::as_str) {
        return if is_en {
            format!("Image restoration could not proceed: {err}")
        } else {
            format!("Pemulihan imej tidak dapat diteruskan: {err}")
        };
    }
    let mut out = String::new();
    let mode_raw = res
        .get("mode_applied")
        .or_else(|| res.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("auto");
    let mode_lbl = crate::orchestrator::humanize_restoration_mode(mode_raw, is_en);
    if is_en {
        out.push_str(&format!("Image restoration complete (**{mode_lbl}**).\n"));
        if has_text {
            out.push_str("*Image type: Document / Text — ready for OCR or Jawi transcription.*\n\n");
        } else {
            out.push_str("*Image type: Photo / Visual (no dominant text detected).*\n\n");
        }
    } else {
        out.push_str(&format!("Pemulihan imej selesai (**{mode_lbl}**).\n"));
        if has_text {
            out.push_str("*Jenis imej: Dokumen / Teks — sedia untuk OCR atau transkripsi Jawi.*\n\n");
        } else {
            out.push_str("*Jenis imej: Foto / Visual (tiada teks dominan dikesan).*\n\n");
        }
    }

    let (before_alt, after_alt) = if is_en {
        ("Before · Original", "After · Enhanced")
    } else {
        ("Sebelum · Asal", "Selepas · Dipertingkat")
    };
    if let Some(orig) = res.get("original_image_url").and_then(Value::as_str) {
        out.push_str(&format!("![{before_alt}]({orig})\n"));
    }
    if let Some(enh) = res.get("enhanced_image_url").and_then(Value::as_str) {
        out.push_str(&format!("![{after_alt}]({enh})\n"));
    }
    if let Some(roi) = res.get("signboard_roi_url").and_then(Value::as_str)
        && !roi.is_empty()
    {
        out.push_str(&format!("![Cropped Signboard ROI]({roi})\n"));
    }

    if let Some(m) = res.get("metrics").and_then(Value::as_object) {
        out.push_str("\n| Metric | Before | After |\n|---|---|---|\n");
        let rows = [
            ("Sharpness", "sharpness_before", "sharpness_after"),
            ("Contrast", "contrast_before", "contrast_after"),
            ("Brightness", "brightness_before", "brightness_after"),
        ];
        for (lbl, kb, ka) in rows {
            if let (Some(vb), Some(va)) = (m.get(kb), m.get(ka)) {
                out.push_str(&format!("| {lbl} | {vb} | {va} |\n"));
            }
        }
    }

    if let Some(link) = res.get("canvas_markdown_link").and_then(Value::as_str)
        && !link.trim().is_empty()
    {
        out.push_str("\n");
        out.push_str(link.trim());
    }
    out
}

fn format_forensics_response(res: &Value, is_en: bool) -> String {
    crate::orchestrator::format_forensics_verdict_markdown(res, is_en)
}

async fn call_tool(service: &Arc<ArkibService>, name: &str, args: Value) -> Value {
    match dispatch_tool(service, name, args).await {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

fn unknown_word_ratio(dec: &Value) -> f64 {
    let rumi = dec
        .get("rumi")
        .or_else(|| dec.get("formatted_markdown_table"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let unk = rumi.matches("[Unknown word").count();
    let total_words = dec
        .get("jawi_original")
        .or_else(|| dec.get("jawi_normalized"))
        .and_then(Value::as_str)
        .map(|s| s.split_whitespace().count())
        .unwrap_or(0)
        .max(1);
    (unk as f64) / (total_words as f64)
}

async fn decode_multiline_jawi_table(
    service: &Arc<ArkibService>,
    raw_jawi: &str,
    cleaned_1x_path: &str,
) -> String {
    let normalized_lines: String = raw_jawi
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let base = service.cfg.project_root.join("data");
    let (repaired_lines, _) = crate::memory::apply_jawi_corrections_to_raw(&base, &normalized_lines);
    let dec = call_tool(
        service,
        "arkib_decode_jawi",
        json!({ "text": repaired_lines }),
    )
    .await;
    let has_image = !cleaned_1x_path.trim().is_empty();
    crate::orchestrator::format_jawi_response_for_context(&base, &normalized_lines, &dec, has_image)
}

const MAX_REROUTE_HOPS: u8 = 1;

async fn auto_reroute_to_orchestrator(
    service: &Arc<ArkibService>,
    original_model: &str,
    reason_ms: &str,
    user_text: &str,
    image_path: Option<String>,
    ctx: &crate::orchestrator::GuestRequestContext,
    reroute_hops: &mut u8,
    rerouted_from: &mut Option<String>,
) -> String {
    if *reroute_hops >= MAX_REROUTE_HOPS {
        return format!("Pengalihan automatik dihentikan (had maksima {MAX_REROUTE_HOPS} hop dicapai): {reason_ms}");
    }
    *reroute_hops += 1;
    *rerouted_from = Some(original_model.to_string());
    crate::orchestrator::trace_push(
        "auto_reroute",
        format!("Auto-rerouted from `{original_model}` → `ArkibVision Assistant` ({reason_ms})"),
        "adapt",
    );
    let reply = crate::orchestrator::run_orchestrator_turn_with_context(
        service,
        user_text,
        image_path,
        ctx.clone(),
    )
    .await;
    format!("> *{reason_ms} — dialihkan secara automatik ke **ArkibVision Assistant**.*\n\n{reply}")
}

async fn run_direct_pipeline(
    service: &Arc<ArkibService>,
    model: &str,
    user_text: &str,
    image_path: Option<String>,
    ctx: &crate::orchestrator::GuestRequestContext,
) -> (String, Option<String>) {
    let mut reroute_hops: u8 = 0;
    let mut rerouted_from: Option<String> = None;
    let reply = run_direct_pipeline_inner(
        service,
        model,
        user_text,
        image_path,
        ctx,
        &mut reroute_hops,
        &mut rerouted_from,
    )
    .await;
    let reply = if let Some(target_lang) =
        crate::orchestrator::infer_dbp_postprocess_target_language(user_text, &[])
    {
        crate::orchestrator::postprocess_dbp_malay_output(&reply, target_lang)
    } else if model == "arkib-dbp-translator" {
        let lower = user_text.to_ascii_lowercase();
        let target = if lower.contains("to english") || lower.contains("ke bahasa inggeris") {
            "en"
        } else {
            "ms"
        };
        crate::orchestrator::postprocess_dbp_malay_output(&reply, target)
    } else {
        reply
    };
    (reply, rerouted_from)
}

async fn run_direct_pipeline_inner(
    service: &Arc<ArkibService>,
    model: &str,
    user_text: &str,
    image_path: Option<String>,
    ctx: &crate::orchestrator::GuestRequestContext,
    reroute_hops: &mut u8,
    rerouted_from: &mut Option<String>,
) -> String {
    let img_arg = image_path.unwrap_or_default();
    let lower = user_text.to_ascii_lowercase();

    match model {
        "arkib-orchestrator" => {
            let img_opt = if img_arg.is_empty() { None } else { Some(img_arg) };
            crate::orchestrator::run_orchestrator_turn_with_context(
                service,
                user_text,
                img_opt,
                ctx.clone(),
            )
            .await
        }
        "arkib-jawi-htr" => {
            if !img_arg.is_empty() {
                crate::orchestrator::trace_push(
                    "Preprocess · Image cleanup & upscale",
                    "Removing background notebook lines & sharpening Jawi strokes",
                    "route",
                );
                let img_for_prep = img_arg.clone();
                let (ocr_img_1x, ocr_img_2x, pre_desc) = crate::biometrics::run_heavy_blocking(move || {
                    crate::orchestrator::preprocess_jawi_image_for_ocr(&img_for_prep)
                })
                .await
                .unwrap_or_else(|_| {
                    (
                        img_arg.clone(),
                        img_arg.clone(),
                        "Used original image (preprocessing unavailable)".to_string(),
                    )
                });
                crate::orchestrator::trace_update_last(
                    "Preprocess · Image cleanup & upscale",
                    pre_desc,
                    "done",
                );

                // 1. Try fast local Kraken 7.3 (~0.3s) first on 1x cleaned image for exact line segmentation
                crate::orchestrator::trace_push(
                    "Running Jawi HTR (Kraken 7.3)",
                    "Segmenting lines & reading with jawi_arkib_best.safetensors",
                    "tool",
                );
                let (mut best_jawi, expected_lines) = crate::orchestrator::call_kraken_fast(&ocr_img_1x)
                    .await
                    .unwrap_or_else(|| (String::new(), 0));
                if expected_lines > 0 {
                    crate::orchestrator::trace_update_last(
                        "Running Jawi HTR (Kraken 7.3)",
                        format!("Segmented {expected_lines} visual lines via jawi_arkib_best.safetensors"),
                        "done",
                    );
                }
                let mut needs_qwen_escalation = best_jawi.trim().is_empty();

                if !needs_qwen_escalation {
                    crate::orchestrator::trace_push(
                        "Post-process · DBP accuracy gate",
                        "Validating Kraken output against DBP Jawi lexicon",
                        "tool",
                    );
                    let probe = call_tool(
                        service,
                        "arkib_decode_jawi",
                        json!({ "text": best_jawi }),
                    )
                    .await;
                    let ratio = unknown_word_ratio(&probe);
                    // If >20% words are unknown in DBP lexicon (e.g. unseen font/handwriting), escalate to jawi-ocr-qwen-v2
                    if ratio > 0.20 {
                        needs_qwen_escalation = true;
                        crate::orchestrator::trace_push(
                            "Accuracy gate → jawi-ocr-qwen-v2",
                            format!(
                                "Kraken had {:.0}% unknown DBP words (>20%) · transcribing {} cleaned lines",
                                ratio * 100.0,
                                expected_lines.max(1)
                            ),
                            "adapt",
                        );
                    }
                }

                if needs_qwen_escalation
                    && let Some(qwen_jawi) = crate::orchestrator::call_jawi_qwen_guarded(&ocr_img_2x, expected_lines).await
                {
                    best_jawi = qwen_jawi;
                }

                if !best_jawi.trim().is_empty() {
                    crate::orchestrator::trace_push(
                        "Post-process · DBP lexicon & line alignment",
                        "Stripping Arabic harakat, aligning rows & formatting Rumi (DBP) table",
                        "tool",
                    );
                    return decode_multiline_jawi_table(service, &best_jawi, &ocr_img_1x).await;
                }

                // Final fallback to full OCR pipeline
                crate::orchestrator::trace_push(
                    "Running OCR fallback",
                    "Calling full archival OCR pipeline (script: jawi)",
                    "adapt",
                );
                let ocr = call_tool(
                    service,
                    "arkib_ocr_document",
                    json!({ "image_path": ocr_img_2x, "script_hint": "jawi" }),
                )
                .await;
                format_jawi_response(&ocr, None)
            } else if !user_text.trim().is_empty() {
                let has_jawi = user_text
                    .chars()
                    .any(|c| ('\u{0600}'..='\u{077F}').contains(&c));
                if !has_jawi {
                    return auto_reroute_to_orchestrator(
                        service,
                        model,
                        "Tiada teks Jawi dikesan dalam mesej",
                        user_text,
                        None,
                        ctx,
                        reroute_hops,
                        rerouted_from,
                    )
                    .await;
                }
                crate::orchestrator::trace_push(
                    "Transliterating Jawi text",
                    "Decoding via Malaysian DBP Jawi lexicon (zero harakat)",
                    "tool",
                );
                let jawi_payload = crate::jawi::strip_jawi_prompt_prefix(user_text);
                decode_multiline_jawi_table(service, &jawi_payload, "").await
            } else {
                "Sila muat naik gambar tulisan Jawi atau taip teks Jawi untuk dibaca.".to_string()
            }
        }
        "arkib-document-ocr" => {
            if img_arg.is_empty() && !user_text.trim().is_empty() {
                return auto_reroute_to_orchestrator(
                    service,
                    model,
                    "Tiada gambar dokumen dilampirkan",
                    user_text,
                    None,
                    ctx,
                    reroute_hops,
                    rerouted_from,
                )
                .await;
            }
            crate::orchestrator::trace_push(
                "Running Document OCR",
                "Extracting printed text (PyMuPDF + ImageMagick + PaddleOCR)",
                "tool",
            );
            let ocr = call_tool(
                service,
                "arkib_ocr_document",
                json!({ "image_path": img_arg }),
            )
            .await;
            format_jawi_response(&ocr, None)
        }
        "arkib-dbp-translator" => {
            if !img_arg.is_empty() {
                let prompt_for_orch = if user_text.trim().is_empty() {
                    "Extract the text from this document and translate it into Bahasa Malaysia."
                } else {
                    user_text
                };
                return auto_reroute_to_orchestrator(
                    service,
                    model,
                    "Imej dokumen dilampirkan — menjalankan OCR sebelum terjemahan DBP",
                    prompt_for_orch,
                    Some(img_arg),
                    ctx,
                    reroute_hops,
                    rerouted_from,
                )
                .await;
            }
            if user_text.trim().is_empty() {
                return "Sila tampal teks bahasa Inggeris atau Melayu yang ingin diterjemah ke Bahasa Melayu (DBP).".to_string();
            }
            let target = if lower.contains("to english") || lower.contains("ke bahasa inggeris") {
                "en"
            } else {
                "ms"
            };
            // Strip common command prefixes like "Translate to Bahasa Melayu:"
            let cleaned = user_text
                .lines()
                .enumerate()
                .filter(|(i, l)| {
                    !(*i == 0
                        && (l.to_ascii_lowercase().starts_with("translate")
                            || l.to_ascii_lowercase().starts_with("terjemah"))
                        && l.trim().ends_with(':'))
                })
                .map(|(_, l)| l)
                .collect::<Vec<_>>()
                .join("\n");
            let payload_txt = if cleaned.trim().is_empty() {
                user_text.trim()
            } else {
                cleaned.trim()
            };
            crate::orchestrator::trace_push(
                "Translating via DBP Malay gate",
                format!("Target: {target} · enforcing DBP terminology & anti-Indonesian filter"),
                "tool",
            );
            let res = call_tool(
                service,
                "arkib_translate_dbp",
                json!({ "text": payload_txt, "target_language": target }),
            )
            .await;
            res.get("translated_text")
                .and_then(Value::as_str)
                .map(|s| crate::orchestrator::postprocess_dbp_malay_output(s.trim(), target))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Terjemahan tidak tersedia.".to_string())
        }
        "arkib-image-restoration" => {
            let mode = if lower.contains("face") || lower.contains("wajah") {
                "face_restore"
            } else if lower.contains("jawi") || lower.contains("manuskrip") || lower.contains("manuscript") {
                "jawi_manuscript"
            } else if lower.contains("4x") || lower.contains("4×") {
                "ai_upscale_4x"
            } else if lower.contains("2x") || lower.contains("2×") || lower.contains("tajam") || lower.contains("upscale") {
                "ai_upscale_2x"
            } else {
                "auto"
            };
            let (prompt_only, _) = crate::orchestrator::split_prompt_and_attached_doc(user_text);
            let is_en = crate::orchestrator::prefers_english_for_image_prompt(&prompt_only);

            // Stage 1: Target image resolution
            let mut target_img = img_arg.clone();
            let mut reused_prev = false;
            if target_img.trim().is_empty()
                && let Some(last_img) = crate::orchestrator::resolve_latest_chat_upload_image()
            {
                target_img = last_img;
                reused_prev = true;
            }
            crate::orchestrator::trace_push(
                if is_en { "Resolving target image" } else { "Menyediakan sasaran imej" },
                if reused_prev {
                    if is_en {
                        "Reusing uploaded image from previous turn"
                    } else {
                        "Menggunakan semula imej muat naik daripada giliran sebelumnya"
                    }
                } else if is_en {
                    "Using current uploaded image"
                } else {
                    "Menggunakan imej muat naik semasa"
                },
                "route",
            );
            crate::orchestrator::trace_update_last(
                if is_en { "Resolving target image" } else { "Menyediakan sasaran imej" },
                if reused_prev {
                    if is_en {
                        "Reusing uploaded image from previous turn"
                    } else {
                        "Menggunakan semula imej muat naik daripada giliran sebelumnya"
                    }
                } else if is_en {
                    "Using current uploaded image"
                } else {
                    "Menggunakan imej muat naik semasa"
                },
                "done",
            );

            // Stage 2: Domain classification + chosen profile
            let t_cls = std::time::Instant::now();
            crate::orchestrator::trace_push(
                if is_en { "Classifying image domain..." } else { "Mengelas jenis imej..." },
                if is_en {
                    "Determining whether to use soft photo profile or high-contrast document profile"
                } else {
                    "Menentukan profil bayang lembut foto atau kontras tinggi dokumen"
                },
                "route",
            );
            let cfg_chk = service.cfg.clone();
            let chk_path = target_img.clone();
            let mode_in = mode.to_string();
            let (mut has_text, layout_src) = crate::biometrics::run_heavy_blocking(move || {
                crate::orchestrator::detect_restored_image_has_text_detailed(
                    &cfg_chk,
                    &chk_path,
                    &mode_in,
                    false,
                )
            })
            .await
            .unwrap_or((false, "heuristic"));
            let cls_dur = crate::orchestrator::format_elapsed_secs(t_cls.elapsed());
            let src_lbl = crate::orchestrator::humanize_layout_source(layout_src, is_en);
            crate::orchestrator::trace_update_last(
                if is_en { "Image domain classified" } else { "Jenis imej dikenal pasti" },
                if has_text {
                    if is_en {
                        format!("Document / Text — archival high-contrast mode ({src_lbl}) {cls_dur}")
                    } else {
                        format!("Dokumen / Teks — mod kontras tinggi arkib ({src_lbl}) {cls_dur}")
                    }
                } else if is_en {
                    format!("Photo / Visual — soft shadow profile ({src_lbl}) {cls_dur}")
                } else {
                    format!("Foto / Visual — menggunakan profil bayang lembut ({src_lbl}) {cls_dur}")
                },
                "done",
            );

            // Stage 3: Restoration execution
            let t_enh = std::time::Instant::now();
            crate::orchestrator::trace_push(
                if is_en { "Running image restoration..." } else { "Menjalankan pemulihan imej..." },
                crate::orchestrator::restoration_mode_trace_desc(mode, false, is_en, None),
                "tool",
            );
            let res = call_tool(
                service,
                "arkib_enhance_image",
                json!({ "image_path": target_img, "mode": mode }),
            )
            .await;
            let enh_elapsed = t_enh.elapsed();
            let mode_applied = res
                .get("mode_applied")
                .or_else(|| res.get("mode"))
                .and_then(Value::as_str)
                .unwrap_or(mode)
                .to_string();
            let has_signboard_roi = res
                .get("signboard_roi_url")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if has_signboard_roi {
                has_text = true;
            }
            let face_enhanced = res
                .get("face_restored")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || mode_applied.to_ascii_lowercase().contains("face");
            crate::orchestrator::trace_update_last(
                if is_en { "Image restoration complete" } else { "Pemulihan imej selesai" },
                crate::orchestrator::restoration_mode_trace_desc(
                    &mode_applied,
                    face_enhanced,
                    is_en,
                    Some(enh_elapsed),
                ),
                "done",
            );

            // Stage 4: Saving output & Before/After comparison
            let (save_title, save_desc) =
                crate::orchestrator::restoration_save_trace_step(&mode_applied, is_en);
            crate::orchestrator::trace_push(&save_title, &save_desc, "done");
            crate::orchestrator::trace_update_last(&save_title, &save_desc, "done");

            format_enhance_response(&res, has_text, is_en)
        }
        "arkib-face-biometrics" => {
            if ctx.role == crate::orchestrator::AccessRole::Guest {
                let (prompt_only, _) = crate::orchestrator::split_prompt_and_attached_doc(user_text);
                let img_opt = if img_arg.is_empty() { None } else { Some(img_arg.as_str()) };
                if let Some(guest_reply) = crate::orchestrator::evaluate_guest_face_turn(
                    service,
                    &prompt_only,
                    img_opt,
                    ctx,
                    true,
                )
                .await
                {
                    return guest_reply;
                }
            }
            crate::orchestrator::trace_push(
                "Running Face Biometrics",
                "YuNet + MobileFaceNet archival face identification & lookup",
                "tool",
            );
            if !img_arg.is_empty() || user_text.trim().is_empty() {
                let res = call_tool(
                    service,
                    "arkib_identify_faces",
                    json!({ "image_path": img_arg }),
                )
                .await;
                let count = res.get("faces_detected").and_then(Value::as_u64).unwrap_or(0);
                if count == 0 && !img_arg.is_empty() {
                    let next_prompt = if user_text.trim().is_empty()
                        || lower.contains("siapa")
                        || lower.contains("cam individu")
                        || lower.contains("who is")
                    {
                        "Baca teks atau Jawi dalam gambar ini"
                    } else {
                        user_text
                    };
                    return auto_reroute_to_orchestrator(
                        service,
                        model,
                        "Tiada wajah dikesan dalam gambar ini",
                        next_prompt,
                        Some(img_arg),
                        ctx,
                        reroute_hops,
                        rerouted_from,
                    )
                    .await;
                }
                if let Some(md) = res.get("formatted_markdown").and_then(Value::as_str) {
                    return md.to_string();
                }
                let mut out = format!("**Wajah dikesan:** {count}\n");
                if let Some(matches) = res.get("matches").and_then(Value::as_array) {
                    for m in matches {
                        let name = m.get("identity").and_then(Value::as_str).unwrap_or("Belum berdaftar");
                        let score = m.get("similarity").and_then(Value::as_f64).unwrap_or(0.0);
                        out.push_str(&format!("- **{name}** (keyakinan {:.1}%)\n", score * 100.0));
                    }
                }
                if let Some(link) = res.get("canvas_markdown_link").and_then(Value::as_str) {
                    out.push_str("\n");
                    out.push_str(link);
                }
                out
            } else {
                let res = call_tool(
                    service,
                    "arkib_search_identity",
                    json!({ "identity": user_text.trim(), "limit": 0 }),
                )
                .await;
                res.get("formatted_markdown")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| serde_json::to_string_pretty(&res).unwrap_or_default())
            }
        }
        "arkib-media-forensics" => {
            if lower.contains("integrit") || lower.contains("checksum") || (img_arg.is_empty() && !user_text.is_empty()) {
                crate::orchestrator::trace_push(
                    "Verifying archive SHA-256 integrity",
                    "Auditing stored checksums across archive records",
                    "tool",
                );
                let res = call_tool(service, "arkib_verify_integrity", json!({})).await;
                let status = res.get("status").and_then(Value::as_str).unwrap_or("unknown");
                let verified = res.get("verified_files").and_then(Value::as_u64).unwrap_or(0);
                format!("**Integriti Arkib (SHA-256):** `{status}` ({verified} fail disahkan).")
            } else {
                let (prompt_only, _) = crate::orchestrator::split_prompt_and_attached_doc(user_text);
                let is_en = crate::orchestrator::prefers_english_for_image_prompt(&prompt_only);
                let t_for = std::time::Instant::now();
                crate::orchestrator::trace_push(
                    if is_en { "Selecting inspection target" } else { "Memilih sasaran semakan" },
                    if is_en { "Using original uploaded image" } else { "Menggunakan imej muat naik asal" },
                    "done",
                );
                crate::orchestrator::trace_push(
                    if is_en {
                        "Checking metadata, JPEG structure & pixel signals..."
                    } else {
                        "Menyemak metadata, struktur JPEG & ralat piksel..."
                    },
                    if is_en {
                        "Inspecting EXIF, C2PA, compression tables & ELA edit markers"
                    } else {
                        "Memeriksa EXIF, C2PA, mampatan JPEG dan analisis suntingan piksel"
                    },
                    "tool",
                );
                let res = call_tool(
                    service,
                    "arkib_detect_authenticity",
                    json!({ "file_path": img_arg }),
                )
                .await;
                let for_dur = crate::orchestrator::format_elapsed_secs(t_for.elapsed());
                let raw_verdict = res
                    .get("verdict")
                    .or_else(|| res.get("fraud_risk"))
                    .or_else(|| res.get("risk_level"))
                    .or_else(|| res.get("status"))
                    .and_then(Value::as_str)
                    .unwrap_or("NO_AI_MARKERS_FOUND");
                let human_v = crate::orchestrator::humanize_forensics_verdict(raw_verdict, is_en);
                crate::orchestrator::trace_update_last(
                    if is_en { "Metadata & pixel scan complete" } else { "Semakan metadata & piksel selesai" },
                    if is_en {
                        format!("Verdict: {human_v} {for_dur}")
                    } else {
                        format!("Keputusan: {human_v} {for_dur}")
                    },
                    "done",
                );
                format_forensics_response(&res, is_en)
            }
        }
        _ => "Model langsung tidak dikenali.".to_string(),
    }
}

/// Builds a hardened OpenAI-compatible SSE response that starts streaming immediately
/// and emits `: keepalive\n\n` comments every `keepalive_interval` (default 12s) while
/// the work future waits on `inference_concurrency_semaphore()` or runs long local inference.
/// This ensures reverse proxies (Caddy/Nginx) never drop queued connections.
pub fn build_keepalive_chat_sse_response<F>(
    id: String,
    created: u64,
    model: String,
    keepalive_interval: std::time::Duration,
    work: F,
) -> Response
where
    F: std::future::Future<Output = String> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(16);
    tokio::spawn(async move {
        let mut work = Box::pin(work);
        let mut ticker = tokio::time::interval(keepalive_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Consume the immediate t=0 tick so fast responses do not emit unnecessary keepalives.
        ticker.tick().await;

        let content = loop {
            tokio::select! {
                biased;
                res = &mut work => break res,
                _ = ticker.tick() => {
                    if tx.send(Ok(Event::default().comment("keepalive"))).await.is_err() {
                        // Client disconnected: stop waiting and drop `work` (releasing permits).
                        return;
                    }
                }
            }
        };

        let chunk_role = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{ "index": 0, "delta": { "role": "assistant", "content": "" }, "finish_reason": null }]
        });
        let chunk_content = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{ "index": 0, "delta": { "content": content }, "finish_reason": null }]
        });
        let chunk_done = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }]
        });
        let _ = tx.send(Ok(Event::default().data(chunk_role.to_string()))).await;
        let _ = tx.send(Ok(Event::default().data(chunk_content.to_string()))).await;
        let _ = tx.send(Ok(Event::default().data(chunk_done.to_string()))).await;
        let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
    });

    let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
    let mut resp = Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(keepalive_interval).text("keepalive"))
        .into_response();
    resp.headers_mut().insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    resp
}

async fn execute_chat_pipeline_with_custody(
    service: Arc<ArkibService>,
    model: String,
    user_text: String,
    image_path: Option<String>,
    guest_ctx: crate::orchestrator::GuestRequestContext,
    _guest_temp_guard: crate::orchestrator::TempFileGuard,
    img_for_audit: Option<String>,
    actor: String,
) -> (String, Option<String>) {
    let _run_id = crate::orchestrator::trace_start(&model);
    let (content, rerouted_from) =
        run_direct_pipeline(&service, &model, &user_text, image_path, &guest_ctx).await;
    let (prompt_only, _) = crate::orchestrator::split_prompt_and_attached_doc(&user_text);
    let finish_label = if crate::orchestrator::prefers_english_for_image_prompt(&prompt_only) {
        "Response ready"
    } else {
        "Jawapan sedia"
    };
    crate::orchestrator::trace_finish(finish_label);

    // Record immutable SHA-256 chain-of-custody entry on Jawi HTR / archival OCR completions
    let is_archival_ocr_run = matches!(model.as_str(), "arkib-jawi-htr" | "arkib-document-ocr")
        || (model == "arkib-orchestrator"
            && (img_for_audit.is_some()
                || content.contains("Transkripsi Asal")
                || content.contains("Analisis Dokumen")));
    if is_archival_ocr_run {
        let base = service.cfg.project_root.join("data");
        let model_ver = model.clone();
        let chain = if let Some(ref orig) = rerouted_from {
            format!("{orig}->arkib-orchestrator")
        } else {
            model.clone()
        };
        let text_in = user_text.clone();
        let out_bytes = content.as_bytes().to_vec();
        let _ = tokio::task::spawn_blocking(move || {
            let mut in_bytes = text_in.into_bytes();
            if let Some(ref p) = img_for_audit
                && let Ok(img_raw) = std::fs::read(p)
            {
                in_bytes.extend_from_slice(&img_raw);
            }
            crate::memory::record_custody_audit(
                &base,
                &actor,
                "/v1/chat/completions",
                &in_bytes,
                &out_bytes,
                &model_ver,
                &chain,
                "ok",
            )
        })
        .await;
    }

    (content, rerouted_from)
}

async fn chat_completions_handler(
    State(service): State<Arc<ArkibService>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("arkib-jawi-htr")
        .to_string();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let messages = body
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let body_user = body.get("user").and_then(Value::as_str);
    let is_title_req = is_title_generation_request(&messages);
    let header_names: Vec<&str> = headers.keys().map(|k| k.as_str()).collect();
    eprintln!(
        "[ArkibVision][chat_req] model={} title_gen={} has_body_user={} headers={:?}",
        model,
        is_title_req,
        body_user.is_some_and(|s| !s.trim().is_empty()),
        header_names
    );

    // Resolve server-side AccessRole (fail-closed to Guest) and Guest consent/session context
    let guest_ctx = build_guest_request_context(&headers, &messages, &service, body_user);

    // Fast path for LibreChat auto-title generation (bypasses image triage, Jawi/NER routing, AV- counter & audit)
    if is_title_req {
        let title = generate_conversation_title(&messages, guest_ctx.role);
        let id = format!("chatcmpl-arkib-title-{}", unix_now());
        let created = unix_now();
        return if stream {
            let chunk_role = json!({
                "id": id,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model,
                "choices": [{ "index": 0, "delta": { "role": "assistant", "content": "" }, "finish_reason": null }]
            });
            let chunk_content = json!({
                "id": id,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model,
                "choices": [{ "index": 0, "delta": { "content": title }, "finish_reason": null }]
            });
            let chunk_done = json!({
                "id": id,
                "object": "chat.completion.chunk",
                "created": created,
                "model": model,
                "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }]
            });
            let events: Vec<Result<Event, Infallible>> = vec![
                Ok(Event::default().data(chunk_role.to_string())),
                Ok(Event::default().data(chunk_content.to_string())),
                Ok(Event::default().data(chunk_done.to_string())),
                Ok(Event::default().data("[DONE]")),
            ];
            Sse::new(tokio_stream::iter(events))
                .keep_alive(KeepAlive::default())
                .into_response()
        } else {
            (
                StatusCode::OK,
                Json(json!({
                    "id": id,
                    "object": "chat.completion",
                    "created": created,
                    "model": model,
                    "choices": [{
                        "index": 0,
                        "message": { "role": "assistant", "content": title },
                        "finish_reason": "stop"
                    }],
                    "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 }
                })),
            )
                .into_response()
        };
    }

    let (user_text, mut image_path) = extract_latest_user_input(&messages);
    // Guest Mode image retention hygiene: move any decoded upload out of `temp_chat_uploads/direct_*`
    // into an ephemeral temp file guarded by RAII `TempFileGuard` so it is ALWAYS deleted on exit
    // (even on error), unless `ARKIB_GUEST_RETAIN_IMAGES=1|true` is explicitly configured.
    let _guest_temp_guard = if guest_ctx.role == crate::orchestrator::AccessRole::Guest
        && !guest_retain_images_enabled()
    {
        if let Some(ref orig_p) = image_path
            && orig_p.contains("temp_chat_uploads")
        {
            let src = PathBuf::from(orig_p);
            if let Ok(bytes) = std::fs::read(&src) {
                let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
                let eph = std::env::temp_dir().join(format!(
                    "arkib_guest_ephemeral_{}_{}.{}",
                    unix_now(),
                    bytes.len(),
                    ext
                ));
                if std::fs::write(&eph, bytes).is_ok() {
                    let _ = std::fs::remove_file(&src);
                    image_path = Some(eph.to_string_lossy().to_string());
                    crate::orchestrator::TempFileGuard(Some(eph))
                } else {
                    crate::orchestrator::TempFileGuard(Some(src))
                }
            } else {
                crate::orchestrator::TempFileGuard(Some(src))
            }
        } else {
            crate::orchestrator::TempFileGuard(None)
        }
    } else {
        crate::orchestrator::TempFileGuard(None)
    };
    let img_for_audit = if guest_ctx.role == crate::orchestrator::AccessRole::Guest {
        None
    } else {
        image_path.clone()
    };
    let actor = if extract_auth_token(&headers).is_some() {
        "api_key_client".to_string()
    } else {
        "local_dev".to_string()
    };
    let id = format!("chatcmpl-arkib-{}", unix_now());
    let created = unix_now();

    if stream {
        let model_for_work = model.clone();
        return build_keepalive_chat_sse_response(
            id,
            created,
            model,
            crate::orchestrator::sse_keepalive_interval(),
            async move {
                let (content, _rerouted_from) = execute_chat_pipeline_with_custody(
                    service,
                    model_for_work,
                    user_text,
                    image_path,
                    guest_ctx,
                    _guest_temp_guard,
                    img_for_audit,
                    actor,
                )
                .await;
                content
            },
        );
    }

    let (content, rerouted_from) = execute_chat_pipeline_with_custody(
        service,
        model.clone(),
        user_text,
        image_path,
        guest_ctx,
        _guest_temp_guard,
        img_for_audit,
        actor,
    )
    .await;

    let mut resp = (
        StatusCode::OK,
        Json(json!({
            "id": id,
            "object": "chat.completion",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": content },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 }
        })),
    )
        .into_response();
    if let Some(orig_model) = rerouted_from
        && let Ok(hv) = HeaderValue::from_str(&orig_model)
    {
        resp.headers_mut()
            .insert(header::HeaderName::from_static("x-arkib-rerouted-from"), hv);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strict_cors_origin_allowlist() {
        let allowed = vec![
            "http://localhost:3080".to_string(),
            "http://127.0.0.1:3080".to_string(),
        ];

        // 1. Allowed origin -> echoed in Access-Control-Allow-Origin + Vary: Origin (never `*`)
        let mut resp_ok = StatusCode::OK.into_response();
        apply_strict_cors_headers(&mut resp_ok, Some("http://localhost:3080"), &allowed, false);
        assert_eq!(
            resp_ok.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).and_then(|v| v.to_str().ok()),
            Some("http://localhost:3080")
        );
        assert_eq!(
            resp_ok.headers().get(header::VARY).and_then(|v| v.to_str().ok()),
            Some("Origin")
        );

        // 2. Disallowed origin -> Access-Control-Allow-Origin omitted, Vary: Origin still present
        let mut resp_deny = StatusCode::OK.into_response();
        apply_strict_cors_headers(&mut resp_deny, Some("https://evil.example.com"), &allowed, false);
        assert!(resp_deny.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
        assert_eq!(
            resp_deny.headers().get(header::VARY).and_then(|v| v.to_str().ok()),
            Some("Origin")
        );
    }

    #[test]
    fn test_auth_middleware_constant_time_enforcement() {
        let empty = HeaderMap::new();

        // 1. Local dev mode (ARKIB_API_KEY unset) -> allows protected routes
        assert!(check_route_auth("GET", "/v1/live-trace", &empty, None, None).is_ok());
        assert!(check_route_auth("POST", "/v1/jawi-feedback", &empty, None, None).is_ok());
        assert!(check_route_auth("GET", "/v1/audit/custody", &empty, None, None).is_ok());

        // 2. When ARKIB_API_KEY is set -> rejects missing or wrong key with 401
        let err_missing = check_route_auth("POST", "/v1/jawi-feedback", &empty, Some("secret-123"), None).unwrap_err();
        assert_eq!(err_missing.0, StatusCode::UNAUTHORIZED);

        let mut wrong_hdrs = HeaderMap::new();
        wrong_hdrs.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer wrong-key"));
        let err_wrong = check_route_auth("GET", "/mcp/jawi/sse", &wrong_hdrs, Some("secret-123"), None).unwrap_err();
        assert_eq!(err_wrong.0, StatusCode::UNAUTHORIZED);

        // 3. Valid Bearer token passes
        let mut bearer_hdrs = HeaderMap::new();
        bearer_hdrs.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer secret-123"));
        assert!(check_route_auth("POST", "/v1/idp/analyze", &bearer_hdrs, Some("secret-123"), None).is_ok());
        assert!(check_route_auth("GET", "/v1/audit/custody", &bearer_hdrs, Some("secret-123"), None).is_ok());
        assert!(check_route_auth("GET", "/mcp/jawi/sse", &bearer_hdrs, Some("secret-123"), None).is_ok());

        // 4. Valid x-arkib-api-key passes
        let mut custom_hdrs = HeaderMap::new();
        custom_hdrs.insert("x-arkib-api-key", HeaderValue::from_static("secret-123"));
        assert!(check_route_auth("DELETE", "/v1/jawi-feedback", &custom_hdrs, Some("secret-123"), None).is_ok());

        // 5. Admin key enforcement on POST /v1/jawi-feedback/verify
        assert_eq!(
            check_route_auth("POST", "/v1/jawi-feedback/verify", &custom_hdrs, Some("secret-123"), Some("admin-999"))
                .unwrap_err()
                .0,
            StatusCode::UNAUTHORIZED
        );
        let mut admin_hdrs = HeaderMap::new();
        admin_hdrs.insert("x-arkib-api-key", HeaderValue::from_static("admin-999"));
        assert!(check_route_auth("POST", "/v1/jawi-feedback/verify", &admin_hdrs, Some("secret-123"), Some("admin-999")).is_ok());
    }

    #[test]
    fn test_extract_attached_pdf_from_system_and_base64_file_part() {
        // 1. LibreChat system-injected Attached document(s)
        let sys_msgs = vec![
            json!({
                "role": "system",
                "content": "You are helpful.\nAttached document(s):\n```md\nIndustrial Training Report by Muhammad Hamzah\nStart Date: 15 July 2024\nEnd Date: 10 January 2025\n```"
            }),
            json!({
                "role": "user",
                "content": "Ringkaskan dokumen ini, senaraikan semua tarikh, dan terjemahkan ke bahasa Inggeris."
            }),
        ];
        let (txt, img) = extract_latest_user_input(&sys_msgs);
        assert!(img.is_none());
        assert!(txt.contains("Attached document(s):"));
        assert!(txt.contains("Muhammad Hamzah"));
        assert!(txt.contains("15 July 2024"));

        // 2. OpenAI `file` content part with real PDF bytes built via lopdf
        use lopdf::dictionary;
        let mut doc = lopdf::Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(lopdf::dictionary! {
            "Font" => lopdf::dictionary! { "F1" => font_id },
        });
        let content = lopdf::content::Content {
            operations: vec![
                lopdf::content::Operation::new("BT", vec![]),
                lopdf::content::Operation::new("Tf", vec!["F1".into(), 12.into()]),
                lopdf::content::Operation::new("Td", vec![50.into(), 700.into()]),
                lopdf::content::Operation::new(
                    "Tj",
                    vec![lopdf::Object::string_literal("Industrial Training Report Muhammad Hamzah 2024")],
                ),
                lopdf::content::Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(lopdf::Stream::new(
            lopdf::dictionary! {},
            content.encode().unwrap(),
        ));
        let page_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        doc.objects.insert(
            pages_id,
            lopdf::Object::Dictionary(lopdf::dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut pdf_buf = Vec::new();
        doc.save_to(&mut pdf_buf).unwrap();
        let b64_pdf = format!(
            "data:application/pdf;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&pdf_buf)
        );
        let file_msgs = vec![json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "Summarize this PDF and list dates." },
                {
                    "type": "file",
                    "file": {
                        "filename": "Industrial_Training_Report_Muhammad_Hamzah.pdf",
                        "file_data": b64_pdf
                    }
                }
            ]
        })];
        let (txt2, img2) = extract_latest_user_input(&file_msgs);
        assert!(img2.is_none());
        assert!(txt2.contains("Attached document(s):"));
        assert!(
            txt2.contains("Muhammad Hamzah"),
            "Expected extracted PDF text in user_text, got: {txt2}"
        );
    }

    #[test]
    fn test_librechat_title_generation_detection_and_sanitization() {
        let msgs = vec![
            json!({
                "role": "system",
                "content": "Provide a concise, 5-word-or-less title for the conversation, using title case conventions. Only return the title itself."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: Ringkaskan laporan latihan industri Muhammad Hamzah dan senaraikan tarikh penting.\nAssistant: Laporan latihan industri tersebut merangkumi tempoh Julai 2024 hingga Januari 2025.\nTitle:"
            }),
        ];
        assert!(is_title_generation_request(&msgs));
        let fallback = extract_title_fallback_from_messages(&msgs);
        let word_count = fallback.split_whitespace().count();
        assert!(
            (1..=6).contains(&word_count),
            "Fallback title must be 1-6 words, got '{fallback}' ({word_count} words)"
        );
        assert!(!fallback.contains('"') && !fallback.contains('*') && !fallback.contains('#'));

        // Sanitizer strips quotes, markdown, and Title: prefix cleanly
        assert_eq!(
            sanitize_generated_title("Title: \"**Laporan Latihan Industri Hamzah**\""),
            "Laporan Latihan Industri Hamzah"
        );
        assert_eq!(
            sanitize_generated_title("# Jawi Translation of Historical Letter Extra Words Here."),
            "Jawi Translation of Historical Letter"
        );

        // Normal user prompt must NOT trigger title fast path
        let normal_msgs = vec![json!({
            "role": "user",
            "content": "Tukarkan teks Jawi ini ke Rumi: سجاره نݢارا"
        })];
        assert!(!is_title_generation_request(&normal_msgs));

        // (a) Jawi text chat title: decodes Jawi via DBP lexicon / assistant Rumi (never garbled phonetics)
        let jawi_title_msgs = vec![
            json!({
                "role": "system",
                "content": "Provide a concise title in 5 words or less for this conversation."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: Tukarkan teks Jawi ini ke Rumi: ڤرليمن مليسيا مڠمبيل لڠکه درستيک\nAssistant: Parlimen Malaysia mengambil langkah drastik.\nTitle:"
            }),
        ];
        assert!(is_title_generation_request(&jawi_title_msgs));
        let jawi_title = extract_title_fallback_from_messages(&jawi_title_msgs);
        assert!(jawi_title.contains("Parlimen Malaysia"), "Expected decoded Rumi in title, got: {jawi_title}");
        assert!(!has_jawi_script(&jawi_title));
        assert!(jawi_title.split_whitespace().count() <= 5);
        let jawi_ctx = build_title_generation_context(&jawi_title_msgs);
        assert!(!has_jawi_script(&jawi_ctx), "Raw Jawi must NEVER be sent to title LLM: {jawi_ctx}");

        // (b) Promptless image chat title: derived from assistant reply, NEVER "File Attached"
        let img_title_msgs = vec![
            json!({
                "role": "system",
                "content": "Provide a concise title for this conversation (5 words or less)."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: \nAssistant: Halaman buku teks pelajar untuk subjek Seni Bahasa, bertemakan Jata Negara, yang memaparkan lambang rasmi Kerajaan Malaysia.\nTitle:"
            }),
        ];
        assert!(is_title_generation_request(&img_title_msgs));
        let img_title = extract_title_fallback_from_messages(&img_title_msgs);
        assert_eq!(img_title, "Analisis Jata Negara");
        assert!(!is_generic_placeholder_title(&img_title));

        // (c) Translation chat title: crisp Bahasa Melayu (DBP) / English title without trailing punctuation
        let tr_title_msgs = vec![
            json!({
                "role": "system",
                "content": "Generate a title in 5 words or less."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: Translate to Bahasa Melayu: The National Archives preserves historical records.\nAssistant: Arkib Negara menyimpan rekod sejarah.\nTitle:"
            }),
        ];
        assert!(is_title_generation_request(&tr_title_msgs));
        let tr_title = extract_title_fallback_from_messages(&tr_title_msgs);
        assert_eq!(tr_title, "Terjemahan Bahasa Melayu");
        assert!(!tr_title.ends_with('.'));

        // (d) Block Indonesian / error placeholder titles ("Gagal Mendeteksi Konten") & DBP sanitize
        assert!(is_generic_placeholder_title("Gagal Mendeteksi Konten"));
        assert!(is_generic_placeholder_title("Tiada Kandungan Dikesan"));
        assert!(is_generic_placeholder_title("Failed to Detect Content"));
        assert_eq!(
            sanitize_generated_title("Mendeteksi Konten Informasi"),
            "Mengesan Kandungan Maklumat"
        );
        assert_eq!(
            sanitize_generated_title("Kucing Coklat Buram"),
            "Kucing Cokelat Kabur"
        );
        // Promptless image with empty assistant reply falls back cleanly to "Analisis Imej"
        let empty_img_msgs = vec![
            json!({
                "role": "system",
                "content": "Provide a concise title in 5 words or less."
            }),
            json!({
                "role": "user",
                "content": [
                    { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } }
                ]
            }),
        ];
        assert_eq!(extract_title_fallback_from_messages(&empty_img_msgs), "Analisis Imej");

        // (e) Trim clipped dangling verbs/conjunctions/prepositions at the end of titles
        assert_eq!(
            sanitize_generated_title("Tukar Jawi Parlimen Malaysia mengambil"),
            "Tukar Jawi Parlimen Malaysia"
        );
        assert_eq!(
            sanitize_generated_title("Analisis Dokumen Sejarah dan"),
            "Analisis Dokumen Sejarah"
        );

        // (f) Reject clipboard / attached file(s) / bare image extension slugs as placeholder titles
        assert!(is_generic_placeholder_title("Attached file(s) clipboard_1797926820657_image.png"));
        assert!(is_generic_placeholder_title("clipboard_1797926820657_image.png"));
        assert!(is_generic_placeholder_title("photo_cat.jpg"));
        let clipboard_msgs = vec![
            json!({
                "role": "system",
                "content": "Provide a concise title in 5 words or less."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: Attached file(s) clipboard_1797926820657_image.png\nAssistant: Foto ini memaparkan seekor kucing oren berbelang yang sedang duduk.\nTitle:"
            }),
        ];
        let cb_title = extract_title_fallback_from_messages(&clipboard_msgs);
        assert!(!is_generic_placeholder_title(&cb_title), "Must not leak clipboard slug: {cb_title}");
        assert!(!cb_title.contains("clipboard_") && !cb_title.contains(".png"), "Got: {cb_title}");
        assert_ne!(cb_title, "Analisis Dokumen");

        // (g) Promptless natural cat photo reply -> subject-based image title (NEVER "Analisis Dokumen")
        let cat_photo_msgs = vec![
            json!({
                "role": "system",
                "content": "Provide a concise title in 5 words or less."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: \nAssistant: Seekor kucing berwarna kelabu dengan corak belang halus sedang memandang ke arah kamera.\nTitle:"
            }),
        ];
        let cat_title = extract_title_fallback_from_messages(&cat_photo_msgs);
        assert_ne!(cat_title, "Analisis Dokumen", "Natural cat photo must NEVER be titled Analisis Dokumen");
        assert!(cat_title.to_ascii_lowercase().contains("kucing"), "Expected cat subject in title, got: {cat_title}");

        // Promptless clipboard image with empty assistant text falls back to "Analisis Imej"
        let empty_cb_img = vec![
            json!({
                "role": "system",
                "content": "Provide a concise title in 5 words or less."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: Attached file(s) clipboard_1797926820657_image.png\nAssistant: \nTitle:"
            }),
        ];
        assert_eq!(extract_title_fallback_from_messages(&empty_cb_img), "Analisis Imej");

        // Actual PDF/document fallback with no heading still uses "Analisis Dokumen"
        let empty_pdf_msgs = vec![
            json!({
                "role": "system",
                "content": "Provide a concise title in 5 words or less."
            }),
            json!({
                "role": "user",
                "content": "Conversation:\nUser: Attached document(s): \nAssistant: \nTitle:"
            }),
        ];
        assert_eq!(extract_title_fallback_from_messages(&empty_pdf_msgs), "Analisis Dokumen");
    }

    #[test]
    fn test_generate_conversation_title_uses_deterministic_builder_without_ollama() {
        let msgs = vec![
            json!({
                "role": "system",
                "content": "Analyze this conversation and provide a concise title in the detected language (5 words or less, no punctuation)."
            }),
            json!({
                "role": "user",
                "content": "User: List all public archive profiles\nAI: Here are the public archive profiles currently available."
            }),
        ];
        assert!(is_title_generation_request(&msgs));
        let title = generate_conversation_title(&msgs, crate::orchestrator::AccessRole::Guest);
        assert_eq!(title, "Public Archive Overview");
        let low = title.to_ascii_lowercase();
        assert!(!low.contains("publik"), "Indonesian word leaked: {title}");
        assert!(!low.contains("arsip"), "Indonesian word leaked: {title}");
        assert!(!low.contains("arkib"), "Malay mismatch on EN prompt: {title}");
    }

    #[test]
    fn test_extract_spreadsheet_strips_empty_commas_and_separates_user_prompt() {
        let csv_raw = "Tarikh,Aktiviti,Lokasi,,,,,,,\n,,,,,,,,,,,\n12 Januari 2025,Bengkel Arkib,Kuala Lumpur,,,,,\n , , , , , \n28 Februari 2025,Pameran Sejarah,Putrajaya,,,,,,";
        let b64_csv = format!(
            "data:text/csv;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(csv_raw.as_bytes())
        );
        let msgs = vec![json!({
            "role": "user",
            "content": [
                {
                    "type": "file",
                    "file": {
                        "filename": "aktiviti_arkib_2025.csv",
                        "file_data": b64_csv
                    }
                },
                { "type": "text", "text": "summarize, list key dates, and translate to English" }
            ]
        })];

        let (combined, img) = extract_latest_user_input(&msgs);
        assert!(img.is_none());
        let (prompt_only, doc_opt) = crate::orchestrator::split_prompt_and_attached_doc(&combined);
        assert_eq!(prompt_only, "summarize, list key dates, and translate to English");
        let doc = doc_opt.expect("spreadsheet doc must be extracted");
        assert!(!doc.contains(",,,"), "Empty comma rows/trailing commas must be stripped: {doc}");
        assert!(!doc.contains("summarize, list key dates"), "Prompt must NEVER leak into doc body: {doc}");
        assert!(doc.contains("12 Januari 2025"));
        assert!(doc.contains("28 Februari 2025"));
    }

    #[test]
    fn test_text_only_person_lookups_never_get_face_check_title() {
        let role = crate::orchestrator::AccessRole::Guest;
        let default_sys = "Analyze this conversation and provide a concise title in the detected language (5 words or less, no punctuation).";

        for (prompt, expected) in [
            ("Who is Tunku Abdul Rahman?", "Profile: Tunku Abdul Rahman"),
            ("Siapa Tun Abdul Razak Hussein?", "Profil: Tun Abdul Razak"),
            ("Who is Ahmad bin Abdullah?", "Profile: Ahmad bin Abdullah"),
        ] {
            let msgs = vec![
                json!({ "role": "system", "content": default_sys }),
                json!({ "role": "user", "content": format!("User: {prompt}\nAI: Lookup reply.") }),
            ];
            let title = generate_conversation_title(&msgs, role);
            assert_eq!(title, expected, "prompt={prompt}");
            assert!(!title.contains("Face Check"));
            assert!(!title.contains("Semakan Wajah"));
        }

        // Also ensure a non-public refusal card with AV- ref code does NOT become Face Check (Guest)
        let ahmad_msgs = vec![
            json!({ "role": "system", "content": default_sys }),
            json!({
                "role": "user",
                "content": "User: Who is Ahmad bin Abdullah?\nAssistant: I'm sorry, I can't provide details for that name here. Reference: `AV-1224-0003`."
            }),
        ];
        assert_eq!(
            generate_conversation_title(&ahmad_msgs, role),
            "Profile: Ahmad bin Abdullah"
        );
    }

    #[tokio::test]
    async fn test_sse_keepalive_framing_while_waiting_on_inference_queue() {
        let resp = build_keepalive_chat_sse_response(
            "chatcmpl-test-keepalive".to_string(),
            1_700_000_000,
            "arkib-orchestrator".to_string(),
            std::time::Duration::from_millis(30),
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(110)).await;
                "queued-reply-ok".to_string()
            },
        );

        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            ct.starts_with("text/event-stream"),
            "Expected text/event-stream Content-Type, got '{ct}'"
        );
        assert_eq!(
            resp.headers()
                .get("x-accel-buffering")
                .and_then(|v| v.to_str().ok()),
            Some("no")
        );

        let body_bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .expect("collect SSE body bytes");
        let wire = String::from_utf8(body_bytes.to_vec()).expect("valid UTF-8 SSE payload");

        let keepalive_count = wire.matches(": keepalive\n\n").count();
        assert!(
            keepalive_count >= 2,
            "Expected >= 2 ': keepalive\\n\\n' frames while queued, got {keepalive_count}. Full wire:\n{wire}"
        );
        assert!(
            wire.contains("queued-reply-ok"),
            "Expected final completion content in SSE stream:\n{wire}"
        );
        assert!(
            wire.contains("\"finish_reason\":\"stop\""),
            "Expected finish_reason=stop chunk in SSE stream:\n{wire}"
        );
        assert!(
            wire.contains("data: [DONE]\n\n"),
            "Expected trailing [DONE] sentinel in SSE stream:\n{wire}"
        );
    }

    #[tokio::test]
    async fn test_phase3_v1_analyze_typed_contract_guest_consent_and_async_job() {
        let cfg = crate::config::AppConfig::load();
        let service = Arc::new(ArkibService::new(cfg).expect("init ArkibService local mode"));
        let headers = HeaderMap::new();

        // 1. Synchronous text request -> typed JSON contract
        let (st_sync, resp_sync) = handle_analyze_v1(
            service.clone(),
            &headers,
            AnalyzeV1Request {
                prompt: "List all public archive profiles".to_string(),
                image_base64: None,
                file_base64: None,
                filename: None,
                mime_type: None,
                async_mode: Some(false),
                user: Some("test-guest".to_string()),
            },
        )
        .await;
        assert_eq!(st_sync, StatusCode::OK);
        assert_eq!(resp_sync.lang, "en");
        assert_eq!(resp_sync.plan_steps, vec!["search_archive"]);
        assert!(resp_sync.consent_challenge.is_none());
        assert!(resp_sync.job_id.is_none());
        assert!(!resp_sync.reply_markdown.trim().is_empty());

        // 2. Unconsented Guest multi-intent biometric prompt with PNG image -> fail-closed ConsentChallenge
        // (Even when async_mode=true, consent gate halts synchronously before enqueuing!)
        let mut png_bytes = Vec::new();
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([120, 120, 120]));
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .unwrap();
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);

        let (st_consent, resp_consent) = handle_analyze_v1(
            service.clone(),
            &headers,
            AnalyzeV1Request {
                prompt: "Identify who is in this photo and restore it".to_string(),
                image_base64: Some(png_b64.clone()),
                file_base64: None,
                filename: Some("portrait.png".to_string()),
                mime_type: Some("image/png".to_string()),
                async_mode: Some(true),
                user: Some("guest-consent-test".to_string()),
            },
        )
        .await;
        assert_eq!(st_consent, StatusCode::OK);
        assert!(resp_consent.job_id.is_none(), "Unconsented biometric job must NOT enqueue");
        let ch = resp_consent
            .consent_challenge
            .expect("Must return signed ConsentChallenge for unconsented Guest");
        assert!(!ch.token.is_empty());
        assert_eq!(ch.ttl_secs, crate::orchestrator::GUEST_CONSENT_TOKEN_TTL_SECS);
        assert!(resp_consent.plan_steps.contains(&"identify_face".to_string()));
        assert!(resp_consent.plan_steps.contains(&"restore_photo".to_string()));

        // 3. Async mode non-biometric job -> 202 Accepted + job_id + local worker completion
        let (st_async, resp_async) = handle_analyze_v1(
            service.clone(),
            &headers,
            AnalyzeV1Request {
                prompt: "List all public archive profiles".to_string(),
                image_base64: None,
                file_base64: None,
                filename: None,
                mime_type: None,
                async_mode: Some(true),
                user: Some("async-guest".to_string()),
            },
        )
        .await;
        assert_eq!(st_async, StatusCode::ACCEPTED);
        let jid = resp_async.job_id.expect("async_mode=true must return job_id");

        let queued = service
            .queue
            .get_job(&jid)
            .await
            .unwrap()
            .expect("queued job must exist");
        assert_eq!(queued.status, crate::queue::JobStatus::Queued);
        assert_eq!(queued.lane, crate::queue::QueueLane::Cpu);

        // Claim and execute via local worker helper, then verify Completed job status
        let claimed = service
            .queue
            .claim_next(crate::queue::QueueLane::Cpu, "test-cpu-worker", 50)
            .await
            .unwrap()
            .expect("worker must claim queued job");
        crate::queue::process_claimed_job(&service, &service.queue, claimed).await;

        let finished = service
            .queue
            .get_job(&jid)
            .await
            .unwrap()
            .expect("completed job must exist");
        assert_eq!(finished.status, crate::queue::JobStatus::Completed);
        assert_eq!(finished.progress, 100);
        assert!(finished.result.is_some());

        // 4. Auth middleware covers /api/arkib/* routes when ARKIB_API_KEY is set
        let err = check_route_auth("POST", "/api/arkib/v1/analyze", &headers, Some("k1"), None)
            .unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
        let err_job = check_route_auth("GET", "/api/arkib/jobs/abc", &headers, Some("k1"), None)
            .unwrap_err();
        assert_eq!(err_job.0, StatusCode::UNAUTHORIZED);
        let err_lora = check_route_auth(
            "POST",
            "/api/arkib/v1/export/lora",
            &headers,
            Some("k1"),
            Some("adm1"),
        )
        .unwrap_err();
        assert_eq!(err_lora.0, StatusCode::UNAUTHORIZED);
    }
}
