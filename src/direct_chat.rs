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
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderValue, StatusCode, header};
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

pub fn direct_chat_router(service: Arc<ArkibService>) -> Router {
    Router::new()
        .route("/v1/models", get(list_models_handler))
        .route("/v1/live-trace", get(live_trace_handler))
        .route("/v1/word-crop/{filename}", get(word_crop_handler))
        .route(
            "/v1/jawi-feedback",
            post(jawi_feedback_handler)
                .delete(jawi_feedback_delete_handler)
                .options(jawi_feedback_options),
        )
        .route(
            "/v1/idp/analyze",
            post(idp_analyze_handler).options(jawi_feedback_options),
        )
        .route("/v1/chat/completions", post(chat_completions_handler))
        .with_state(service)
}

async fn jawi_feedback_options() -> Response {
    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("POST, DELETE, OPTIONS"),
    );
    resp.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    resp
}

async fn jawi_feedback_handler(
    State(service): State<Arc<ArkibService>>,
    Json(body): Json<Value>,
) -> Response {
    let raw_ocr = body.get("raw_ocr").and_then(Value::as_str).unwrap_or("");
    let corrected_jawi = body.get("corrected_jawi").and_then(Value::as_str).unwrap_or("");
    let corrected_rumi = body.get("corrected_rumi").and_then(Value::as_str).unwrap_or("");
    let base = service.cfg.project_root.join("data");
    let mut resp = match crate::memory::record_jawi_correction(
        &base,
        raw_ocr,
        corrected_jawi,
        corrected_rumi,
    ) {
        Ok((rec, total)) => (
            StatusCode::OK,
            Json(json!({
                "status": "saved",
                "is_word_split": rec.is_word_split,
                "total_corrections": total,
                "record": rec,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };
    resp.headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp
}

async fn jawi_feedback_delete_handler(
    State(service): State<Arc<ArkibService>>,
    Json(body): Json<Value>,
) -> Response {
    let raw_ocr = body.get("raw_ocr").and_then(Value::as_str).unwrap_or("");
    let base = service.cfg.project_root.join("data");
    let mut resp = match crate::memory::remove_jawi_correction(&base, raw_ocr) {
        Ok(total) => (
            StatusCode::OK,
            Json(json!({ "status": "reverted", "total_corrections": total })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };
    resp.headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp
}

/// Standalone Intelligent Document Processing endpoint (`POST /v1/idp/analyze`):
/// Returns Archival NER (`PERSON`/`ORG`/`LOCATION`/`DATE_MASIHI`/`DATE_HIJRI`/`REF_CODE`),
/// W3C hOCR 1.2 HTML, and optional Optical Mark Recognition (`OMR` checkbox detection) when `image_base64` is supplied.
async fn idp_analyze_handler(Json(body): Json<Value>) -> Response {
    let text = body.get("text").and_then(Value::as_str).unwrap_or("");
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
    let mut resp = (StatusCode::OK, Json(bundle)).into_response();
    resp.headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp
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
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            );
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
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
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

/// Extract latest user text and optional attached image (decoded from data URI to temp file).
fn extract_latest_user_input(messages: &[Value]) -> (String, Option<String>) {
    let mut user_text = String::new();
    let mut image_path: Option<String> = None;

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
                                texts.push(tr.to_string());
                            }
                        }
                    } else if ptype == "image_url" && image_path.is_none() {
                        let url_opt = part
                            .get("image_url")
                            .and_then(|v| v.as_str().or_else(|| v.get("url").and_then(Value::as_str)));
                        if let Some(url) = url_opt {
                            image_path = decode_data_uri_to_temp_file(url);
                        }
                    }
                }
                user_text = texts.join("\n");
            }
            _ => {}
        }
        break;
    }

    (user_text, image_path)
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

fn format_enhance_response(res: &Value) -> String {
    if let Some(err) = res.get("error").and_then(Value::as_str) {
        return format!("Pemulihan imej tidak dapat diteruskan: {err}");
    }
    let mut out = String::new();
    let mode_lbl = res
        .get("mode_applied")
        .or_else(|| res.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("Pemulihan Arkib");
    out.push_str(&format!("Pemulihan imej selesai (**{mode_lbl}**).\n\n"));

    if let Some(orig) = res.get("original_image_url").and_then(Value::as_str) {
        out.push_str(&format!("![Before · Original]({orig})\n"));
    }
    if let Some(enh) = res.get("enhanced_image_url").and_then(Value::as_str) {
        out.push_str(&format!("![After · Enhanced]({enh})\n"));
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

fn format_forensics_response(res: &Value) -> String {
    if let Some(err) = res.get("error").and_then(Value::as_str) {
        return format!("Analisis forensik gagal: {err}");
    }
    let verdict = res
        .get("verdict")
        .or_else(|| res.get("risk_level"))
        .and_then(Value::as_str)
        .unwrap_or("LOW");
    let summary = res
        .get("summary")
        .or_else(|| res.get("explanation"))
        .and_then(Value::as_str)
        .unwrap_or("Analisis ketulenan 4-lapisan selesai.");
    let mut out = format!("**Tahap Risiko Forensik:** `{verdict}`\n\n{summary}\n");
    if let Some(signals) = res.get("signals").and_then(Value::as_array)
        && !signals.is_empty()
    {
        out.push_str("\n| Isyarat | Butiran |\n|---|---|\n");
        for s in signals {
            let name = s.get("name").and_then(Value::as_str).unwrap_or("Isyarat");
            let detail = s.get("detail").and_then(Value::as_str).unwrap_or("-");
            out.push_str(&format!("| {name} | {detail} |\n"));
        }
    }
    if let Some(disc) = res.get("disclaimer").and_then(Value::as_str) {
        out.push_str(&format!("\n> {disc}"));
    }
    out
}

async fn call_tool(service: &Arc<ArkibService>, name: &str, args: Value) -> Value {
    match dispatch_tool(service, name, args).await {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

async fn call_local_kraken_direct(image_path: &str) -> Option<String> {
    let bytes = std::fs::read(image_path).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let url = std::env::var("ARKIB_KRAKEN_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8011/htr".to_string());
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .ok()?;
    let resp = client
        .post(&url)
        .json(&json!({
            "image_base64": b64,
            "text_direction": "horizontal-rl",
            "bidi_reordering": "R"
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let txt = body.get("text").and_then(Value::as_str)?.trim().to_string();
    if txt.is_empty() { None } else { Some(txt) }
}

async fn call_local_jawi_qwen_direct(image_path: &str) -> Option<String> {
    let bytes = std::fs::read(image_path).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .ok()?;
    let resp = client
        .post("http://127.0.0.1:11434/api/chat")
        .json(&json!({
            "model": "jawi-ocr-qwen-v2:latest",
            "stream": false,
            "messages": [{
                "role": "user",
                "content": "Transcribe all Jawi text in this image line by line, putting each visual line on its own separate newline. Keep line breaks exactly as shown in the image. Output ONLY the Jawi lines, no explanation, no Arabic diacritics/harakat.",
                "images": [b64]
            }]
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let txt = body
        .pointer("/message/content")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if txt.is_empty() { None } else { Some(txt) }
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
    _cleaned_1x_path: &str,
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
    crate::orchestrator::format_jawi_two_stage(&base, &normalized_lines, &dec)
}

async fn auto_reroute_to_orchestrator(
    service: &Arc<ArkibService>,
    reason_ms: &str,
    user_text: &str,
    image_path: Option<String>,
) -> String {
    crate::orchestrator::trace_push(
        "Auto-rerouting → ArkibVision Assistant",
        reason_ms,
        "adapt",
    );
    let reply = crate::orchestrator::run_orchestrator_turn(service, user_text, image_path).await;
    format!("> *{reason_ms} — dialihkan secara automatik ke **ArkibVision Assistant**.*\n\n{reply}")
}

async fn run_direct_pipeline(
    service: &Arc<ArkibService>,
    model: &str,
    user_text: &str,
    image_path: Option<String>,
) -> String {
    let img_arg = image_path.unwrap_or_default();
    let lower = user_text.to_ascii_lowercase();

    match model {
        "arkib-orchestrator" => {
            let img_opt = if img_arg.is_empty() { None } else { Some(img_arg) };
            crate::orchestrator::run_orchestrator_turn(service, user_text, img_opt).await
        }
        "arkib-jawi-htr" => {
            if !img_arg.is_empty() {
                crate::orchestrator::trace_push(
                    "Preprocess · Image cleanup & upscale",
                    "Removing background notebook lines & sharpening Jawi strokes",
                    "route",
                );
                let (ocr_img_1x, ocr_img_2x, pre_desc) = crate::orchestrator::preprocess_jawi_image_for_ocr(&img_arg);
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
                    json!({ "file_path": ocr_img_2x, "script_hint": "jawi" }),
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
                        "Tiada teks Jawi dikesan dalam mesej",
                        user_text,
                        None,
                    )
                    .await;
                }
                crate::orchestrator::trace_push(
                    "Transliterating Jawi text",
                    "Decoding via Malaysian DBP Jawi lexicon (zero harakat)",
                    "tool",
                );
                decode_multiline_jawi_table(service, user_text, "").await
            } else {
                "Sila muat naik gambar tulisan Jawi atau taip teks Jawi untuk dibaca.".to_string()
            }
        }
        "arkib-document-ocr" => {
            if img_arg.is_empty() && !user_text.trim().is_empty() {
                return auto_reroute_to_orchestrator(
                    service,
                    "Tiada gambar dokumen dilampirkan",
                    user_text,
                    None,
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
                json!({ "file_path": img_arg }),
            )
            .await;
            format_jawi_response(&ocr, None)
        }
        "arkib-dbp-translator" => {
            if user_text.trim().is_empty() {
                if !img_arg.is_empty() {
                    return auto_reroute_to_orchestrator(
                        service,
                        "Gambar dilampirkan tanpa teks terjemahan",
                        "Baca teks atau Jawi dalam gambar ini",
                        Some(img_arg),
                    )
                    .await;
                }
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
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Terjemahan tidak tersedia.".to_string())
        }
        "arkib-image-restoration" => {
            let mode = if lower.contains("face") || lower.contains("wajah") {
                "face_restore"
            } else if lower.contains("jawi") || lower.contains("manuskrip") || lower.contains("manuscript") {
                "jawi_manuscript"
            } else if lower.contains("4x") {
                "ai_upscale_4x"
            } else if lower.contains("2x") || lower.contains("tajam") || lower.contains("upscale") {
                "ai_upscale_2x"
            } else {
                "auto"
            };
            crate::orchestrator::trace_push(
                "Enhancing archival image",
                format!("Running Image Restoration ({mode})"),
                "tool",
            );
            let res = call_tool(
                service,
                "arkib_enhance_image",
                json!({ "image_path": img_arg, "mode": mode }),
            )
            .await;
            format_enhance_response(&res)
        }
        "arkib-face-biometrics" => {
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
                        "Tiada wajah dikesan dalam gambar ini",
                        next_prompt,
                        Some(img_arg),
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
                crate::orchestrator::trace_push(
                    "Running 4-Layer Forensics",
                    "Inspecting C2PA, EXIF/DQT, ELA & Copy-Move signals",
                    "tool",
                );
                let res = call_tool(
                    service,
                    "arkib_detect_authenticity",
                    json!({ "file_path": img_arg }),
                )
                .await;
                format_forensics_response(&res)
            }
        }
        _ => "Model langsung tidak dikenali.".to_string(),
    }
}

async fn chat_completions_handler(
    State(service): State<Arc<ArkibService>>,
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

    let (user_text, image_path) = extract_latest_user_input(&messages);
    let _run_id = crate::orchestrator::trace_start(&model);
    let content = run_direct_pipeline(&service, &model, &user_text, image_path).await;
    crate::orchestrator::trace_finish("Answer ready");
    let id = format!("chatcmpl-arkib-{}", unix_now());
    let created = unix_now();

    if stream {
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
                    "message": { "role": "assistant", "content": content },
                    "finish_reason": "stop"
                }],
                "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 }
            })),
        )
            .into_response()
    }
}
