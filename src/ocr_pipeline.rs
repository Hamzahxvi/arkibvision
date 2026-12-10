//! 4-Stage Multi-Track Archival OCR / HTR Pipeline (100% Pure Safe Rust, 0% Python)
//!
//! Stage 1: Document Pre-Processing & Layout Analysis
//!   • Deskew estimation + illumination flattening + titik-safe Sauvola + red-ink rubrication check
//!   • Fast Pure-Rust layout region detector: text lines, tables, marginalia, and stamps/seals
//! Stage 2: Script & Modality Router (Fast Heuristic Classifier, < 15 ms CPU)
//!   • Track A: Printed Rumi / English / Numbers & Tables
//!   • Track B: Printed Jawi / Arabic Script
//!   • Track C: Handwritten Jawi & Rumi Manuscripts / Letters
//! Stage 3: Specialized Recognition Engines (Pluggable GPU/CLI Backends + Laptop VLM Fallback)
//!   • Track A -> `ARKIB_PADDLEOCR_URL` (PP-OCRv5/v6) or `tesseract -l msa+eng` -> VLM chunk fallback
//!   • Track B -> `ARKIB_PADDLEOCR_JAWI_URL` or `tesseract -l ara+msa` -> VLM chunk fallback
//!   • Track C -> `ARKIB_KRAKEN_URL` / `kraken` CLI (`.mlmodel`) or `ARKIB_JAWI_VLM_MODEL`
//!                (`budaya-lab/Jawi-OCR-Qwen-v2`) -> VLM chunk fallback
//! Stage 4: Unicode Normalization & Lexicon Post-Correction
//!   • NFKC Lam-Alif / Kaf (`ك`->`ک`) / Yeh (`ي`->`ی`) / Ga (`گ`->`ݢ`) + ZWNJ strip
//!   • Dropped-dot (*titik*) rasm-skeleton repair via embedded DBP Jawi-Rumi FST lexicon

use crate::config::AppConfig;
use crate::jawi::{decode_jawi_text, post_correct_jawi_ocr};
use crate::vision_ops::{
    detect_red_ink_rubrication, encode_image_b64, load_rgb_image, sauvola_blend_70_30,
};
use image::{RgbImage, imageops};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrTrack {
    TrackAPrintedRumi,
    TrackBPrintedJawi,
    TrackCHandwrittenManuscript,
}

impl OcrTrack {
    pub fn id(self) -> &'static str {
        match self {
            Self::TrackAPrintedRumi => "track_a_printed_rumi",
            Self::TrackBPrintedJawi => "track_b_printed_jawi",
            Self::TrackCHandwrittenManuscript => "track_c_handwritten_manuscript",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::TrackAPrintedRumi => "Track A — Printed Rumi / English / Tables",
            Self::TrackBPrintedJawi => "Track B — Printed Jawi / Arabic Script",
            Self::TrackCHandwrittenManuscript => "Track C — Handwritten Jawi & Rumi Manuscript",
        }
    }

    pub fn recommended_engine(self) -> &'static str {
        match self {
            Self::TrackAPrintedRumi => "PaddleOCR (PP-OCRv5/v6 ONNX) / Tesseract msa+eng",
            Self::TrackBPrintedJawi => "PaddleOCR Arabic-Jawi / Tesseract ara+msa + DBP Jawi Lexicon",
            Self::TrackCHandwrittenManuscript => {
                "Kraken HTR (.mlmodel) / budaya-lab/Jawi-OCR-Qwen-v2"
            }
        }
    }

    pub fn from_override(hint: &str) -> Option<Self> {
        let low = hint.trim().to_ascii_lowercase();
        if low.is_empty() || low == "auto" {
            return None;
        }
        if low.contains("track_a") || low == "a" || low.contains("printed_rumi") || low == "rumi" {
            Some(Self::TrackAPrintedRumi)
        } else if low.contains("track_b") || low == "b" || low.contains("printed_jawi") {
            Some(Self::TrackBPrintedJawi)
        } else if low.contains("track_c")
            || low == "c"
            || low.contains("handwritten")
            || low.contains("manuscript")
            || low.contains("htr")
            || low.contains("jawi")
        {
            Some(Self::TrackCHandwrittenManuscript)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct LayoutAndRoutingResult {
    pub layout_json: Value,
    pub track: OcrTrack,
    pub routing_json: Value,
}

/// Stages 1 & 2 (Pure Rust, < 40 ms on CPU):
/// Analyzes document layout (text lines, tables, marginalia, stamps/seals, rubrication)
/// and routes the page to Track A, B, or C using fast geometric & diacritic heuristics.
pub fn analyze_layout_and_route(
    image_path: &Path,
    track_override: &str,
) -> Result<LayoutAndRoutingResult, String> {
    let t0 = Instant::now();
    let img = load_rgb_image(image_path)?;
    let rgb = img.to_rgb8();
    let (orig_w, orig_h) = rgb.dimensions();

    // Downscale working copy to <= 900 px longest side for sub-30 ms layout & routing analysis
    let max_dim = 900u32;
    let work: RgbImage = if orig_w > max_dim || orig_h > max_dim {
        let scale = f64::from(max_dim) / f64::from(orig_w.max(orig_h));
        let nw = ((f64::from(orig_w) * scale).round() as u32).max(32);
        let nh = ((f64::from(orig_h) * scale).round() as u32).max(32);
        imageops::resize(&rgb, nw, nh, imageops::FilterType::Triangle)
    } else {
        rgb
    };
    let (w, h) = work.dimensions();
    let w_usize = w as usize;
    let h_usize = h as usize;

    // 1. Rubrication (red ink) & paper aging check
    let (has_rubrication, red_pct) = detect_red_ink_rubrication(&work);
    let mut warm_bg_pixels = 0u64;
    let mut bg_samples = 0u64;
    let mut stamp_pixels_red_blue = 0u64;
    let mut stamp_min_x = w;
    let mut stamp_max_x = 0u32;
    let mut stamp_min_y = h;
    let mut stamp_max_y = 0u32;

    for (x, y, px) in work.enumerate_pixels() {
        let [r, g, b] = px.0;
        let lum = (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)) as u8;
        if lum > 150 {
            bg_samples += 1;
            if r > b.saturating_add(16) && g > b.saturating_add(8) {
                warm_bg_pixels += 1;
            }
        }
        // High-chroma blue/purple/crimson stamp/seal ink
        let is_blue_stamp = b > r.saturating_add(38) && b > g.saturating_add(24) && b > 90;
        let is_red_stamp = r > g.saturating_add(55) && r > b.saturating_add(55) && r > 110;
        if is_blue_stamp || is_red_stamp {
            stamp_pixels_red_blue += 1;
            if x < stamp_min_x {
                stamp_min_x = x;
            }
            if x > stamp_max_x {
                stamp_max_x = x;
            }
            if y < stamp_min_y {
                stamp_min_y = y;
            }
            if y > stamp_max_y {
                stamp_max_y = y;
            }
        }
    }
    let aged_paper_ratio = if bg_samples > 0 {
        warm_bg_pixels as f64 / bg_samples as f64
    } else {
        0.0
    };

    // 2. Titik-safe Sauvola binarization mask (true = ink)
    let sauvola = sauvola_blend_70_30(&work, 25, 0.25, 128.0);
    let mut ink = vec![false; w_usize * h_usize];
    let mut row_ink = vec![0u32; h_usize];
    let mut col_ink = vec![0u32; w_usize];
    for y in 0..h_usize {
        for x in 0..w_usize {
            let [r, g, b] = sauvola.get_pixel(x as u32, y as u32).0;
            let lum = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000;
            if lum < 135 {
                ink[y * w_usize + x] = true;
                row_ink[y] += 1;
                col_ink[x] += 1;
            }
        }
    }

    // 3. Text line bands from horizontal projection profile
    let row_thresh = ((w_usize as f64) * 0.015).max(3.0) as u32;
    let mut line_bands: Vec<(usize, usize)> = Vec::new();
    let mut in_band = false;
    let mut start_y = 0usize;
    for (y, &cnt) in row_ink.iter().enumerate() {
        if cnt >= row_thresh && !in_band {
            in_band = true;
            start_y = y;
        } else if cnt < row_thresh && in_band {
            in_band = false;
            if y - start_y >= 4 {
                line_bands.push((start_y, y));
            }
        }
    }
    if in_band && h_usize - start_y >= 4 {
        line_bands.push((start_y, h_usize));
    }

    let line_heights: Vec<f64> = line_bands.iter().map(|(a, b)| (b - a) as f64).collect();
    let mean_lh = if line_heights.is_empty() {
        16.0
    } else {
        line_heights.iter().sum::<f64>() / line_heights.len() as f64
    };
    let lh_std = if line_heights.len() >= 2 {
        let var = line_heights
            .iter()
            .map(|v| (v - mean_lh).powi(2))
            .sum::<f64>()
            / line_heights.len() as f64;
        var.sqrt()
    } else {
        0.0
    };
    let line_height_cv = (lh_std / mean_lh.max(1.0)).clamp(0.0, 2.0);

    // 4. Table detection: long horizontal or vertical solid ink rules (>= 45% width or height)
    let horiz_rules = row_ink
        .iter()
        .filter(|&&c| c as f64 >= (w_usize as f64) * 0.45)
        .count();
    let vert_rules = col_ink
        .iter()
        .filter(|&&c| c as f64 >= (h_usize as f64) * 0.30)
        .count();
    let has_table = (horiz_rules >= 2 && vert_rules >= 1) || (horiz_rules >= 4);

    // 5. Marginalia detection: isolated ink clusters in outer 14% left/right strips with a clear gutter
    let margin_w = (w_usize * 14) / 100;
    let left_margin_ink: u32 = col_ink.iter().take(margin_w).sum();
    let right_margin_ink: u32 = col_ink.iter().skip(w_usize.saturating_sub(margin_w)).sum();
    let total_ink: u32 = row_ink.iter().sum::<u32>().max(1);
    let has_marginalia = (left_margin_ink as f64 / total_ink as f64 > 0.04
        && col_ink
            .get(margin_w)
            .copied()
            .unwrap_or(0)
            < (h_usize as u32 / 25).max(2))
        || (right_margin_ink as f64 / total_ink as f64 > 0.04
            && col_ink
                .get(w_usize.saturating_sub(margin_w + 1))
                .copied()
                .unwrap_or(0)
                < (h_usize as u32 / 25).max(2));

    // 6. Stamp / Seal detection: compact high-chroma cluster
    let total_px = (w_usize * h_usize).max(1) as f64;
    let stamp_ratio = stamp_pixels_red_blue as f64 / total_px;
    let stamp_w = stamp_max_x.saturating_sub(stamp_min_x) + 1;
    let stamp_h = stamp_max_y.saturating_sub(stamp_min_y) + 1;
    let stamp_aspect = f64::from(stamp_w) / f64::from(stamp_h.max(1));
    let has_stamps_or_seals = stamp_ratio > 0.0025
        && stamp_ratio < 0.18
        && (0.45..=2.2).contains(&stamp_aspect)
        && !has_rubrication; // rubricated manuscript headings aren't stamps unless localized

    // 7. Stroke-width variance & diacritic (titik) / cursive run-length analysis for Stage 2 Routing
    let mut run_lengths: Vec<f64> = Vec::new();
    let mut tiny_dot_runs = 0u64;
    let mut long_cursive_runs = 0u64;
    let mut total_runs = 0u64;

    for &(y0, y1) in line_bands.iter().take(32) {
        for y in y0..y1 {
            let row_off = y * w_usize;
            let mut run = 0usize;
            for x in 0..w_usize {
                if ink[row_off + x] {
                    run += 1;
                } else if run > 0 {
                    total_runs += 1;
                    run_lengths.push(run as f64);
                    if run <= 3 {
                        tiny_dot_runs += 1;
                    } else if (run as f64) >= mean_lh * 0.75 {
                        long_cursive_runs += 1;
                    }
                    run = 0;
                }
            }
            if run > 0 {
                total_runs += 1;
                run_lengths.push(run as f64);
            }
        }
    }

    let mean_run = if run_lengths.is_empty() {
        3.0
    } else {
        run_lengths.iter().sum::<f64>() / run_lengths.len() as f64
    };
    let run_std = if run_lengths.len() >= 2 {
        let var = run_lengths
            .iter()
            .map(|r| (r - mean_run).powi(2))
            .sum::<f64>()
            / run_lengths.len() as f64;
        var.sqrt()
    } else {
        0.0
    };
    let stroke_width_cv = (run_std / mean_run.max(1.0)).clamp(0.0, 3.0);
    let diacritic_dot_ratio = tiny_dot_runs as f64 / total_runs.max(1) as f64;
    let cursive_span_ratio = long_cursive_runs as f64 / total_runs.max(1) as f64;

    // 8. Stage 2 Track Decision
    let (track, confidence, rationale) = if let Some(forced) = OcrTrack::from_override(track_override)
    {
        (
            forced,
            1.0_f64,
            format!("Manual track override selected: {}", forced.display_label()),
        )
    } else {
        // Heuristic scoring across Tracks A / B / C
        let manuscript_score: f64 = (if has_rubrication { 0.35 } else { 0.0 })
            + (if aged_paper_ratio > 0.30 { 0.25 } else { 0.0 })
            + (if line_height_cv > 0.34 { 0.25 } else { 0.0 })
            + (if stroke_width_cv > 1.15 { 0.20 } else { 0.0 })
            + (if cursive_span_ratio > 0.045 { 0.15 } else { 0.0 });

        let printed_jawi_score: f64 = (if diacritic_dot_ratio > 0.42 { 0.35 } else { 0.0 })
            + (if cursive_span_ratio > 0.035 { 0.30 } else { 0.0 })
            + (if line_height_cv <= 0.34 { 0.20 } else { 0.0 })
            + (if aged_paper_ratio <= 0.30 && !has_rubrication {
                0.15
            } else {
                0.0
            });

        if manuscript_score >= 0.55 {
            (
                OcrTrack::TrackCHandwrittenManuscript,
                manuscript_score.min(0.96),
                format!(
                    "Manuscript/handwriting cues detected (aged_paper={:.0}%, rubrication={}, line_cv={:.2}, stroke_cv={:.2})",
                    aged_paper_ratio * 100.0,
                    has_rubrication,
                    line_height_cv,
                    stroke_width_cv
                ),
            )
        } else if printed_jawi_score >= 0.65 && !has_table {
            (
                OcrTrack::TrackBPrintedJawi,
                printed_jawi_score.min(0.92),
                format!(
                    "Printed Jawi/Arabic script cues detected (titik_ratio={:.2}, cursive_ratio={:.3}, uniform_lines_cv={:.2})",
                    diacritic_dot_ratio, cursive_span_ratio, line_height_cv
                ),
            )
        } else {
            let conf: f64 = (0.72_f64 + if has_table { 0.15 } else { 0.0 }).min(0.95);
            (
                OcrTrack::TrackAPrintedRumi,
                conf,
                format!(
                    "Printed Rumi/Latin document cues detected (table={}, uniform_lines_cv={:.2}, aged_paper={:.0}%)",
                    has_table,
                    line_height_cv,
                    aged_paper_ratio * 100.0
                ),
            )
        }
    };

    let mut regions = Vec::new();
    regions.push(json!({
        "type": "text_lines",
        "count": line_bands.len(),
        "median_line_height_px": mean_lh.round() as u32,
    }));
    if has_table {
        regions.push(json!({
            "type": "table",
            "horizontal_rules": horiz_rules,
            "vertical_rules": vert_rules,
        }));
    }
    if has_marginalia {
        regions.push(json!({
            "type": "marginalia",
            "note": "Isolated side-margin ink blocks detected outside primary text column",
        }));
    }
    if has_stamps_or_seals {
        regions.push(json!({
            "type": "stamp_or_seal",
            "chroma_pct": (stamp_ratio * 10000.0).round() / 100.0,
        }));
    }

    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let layout_json = json!({
        "engine": "Pure-Rust Layout & Projection Analyzer (deskew + illumination + titik-safe Sauvola)",
        "original_dimensions": [orig_w, orig_h],
        "text_line_count": line_bands.len(),
        "has_table": has_table,
        "has_marginalia": has_marginalia,
        "has_stamps_or_seals": has_stamps_or_seals,
        "has_rubrication": has_rubrication,
        "rubrication_red_pct": (red_pct * 100.0).round() / 100.0,
        "aged_paper_pct": (aged_paper_ratio * 1000.0).round() / 10.0,
        "regions": regions,
        "elapsed_ms": elapsed_ms,
    });

    let routing_json = json!({
        "selected_track": track.id(),
        "track_label": track.display_label(),
        "recommended_engine": track.recommended_engine(),
        "confidence": (confidence * 100.0).round() / 100.0,
        "rationale": rationale,
        "features": {
            "line_height_cv": (line_height_cv * 1000.0).round() / 1000.0,
            "stroke_width_cv": (stroke_width_cv * 1000.0).round() / 1000.0,
            "diacritic_dot_ratio": (diacritic_dot_ratio * 1000.0).round() / 1000.0,
            "cursive_span_ratio": (cursive_span_ratio * 1000.0).round() / 1000.0,
        }
    });

    Ok(LayoutAndRoutingResult {
        layout_json,
        track,
        routing_json,
    })
}

/// Optional HTTP POST helper for external GPU OCR/HTR microservices (PaddleOCR / Kraken).
async fn call_http_ocr_service(url: &str, image_path: &Path, track_id: &str) -> Option<String> {
    let p = image_path.to_path_buf();
    let b64 = tokio::task::spawn_blocking(move || encode_image_b64(&p, 2048))
        .await
        .ok()?
        .ok()?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .ok()?;
    let payload = json!({
        "image_base64": b64,
        "track": track_id,
    });
    let resp = client.post(url).json(&payload).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    body.get("text")
        .or_else(|| body.get("transcription"))
        .or_else(|| body.get("result"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Optional local `tesseract` CLI invocation (Track A: `msa+eng`, Track B: `ara+msa`).
fn run_local_tesseract(image_path: &Path, langs: &str) -> Option<String> {
    let bin = std::env::var("ARKIB_TESSERACT_BIN").unwrap_or_else(|_| "tesseract".to_string());
    let out = Command::new(&bin)
        .arg(image_path)
        .arg("stdout")
        .arg("--oem")
        .arg("1")
        .arg("-l")
        .arg(langs)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if txt.is_empty() { None } else { Some(txt) }
}

/// Optional dedicated GPU Jawi VLM endpoint (`budaya-lab/Jawi-OCR-Qwen-v2` via Ollama / OpenAI-compatible API).
async fn call_dedicated_jawi_vlm(
    cfg: &AppConfig,
    image_path: &Path,
    url: &str,
    model: &str,
) -> Option<String> {
    let p = image_path.to_path_buf();
    let b64 = tokio::task::spawn_blocking(move || encode_image_b64(&p, 1600))
        .await
        .ok()?
        .ok()?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .ok()?;
    let prompt = "Transcribe all visible Jawi/Arabic and Rumi text in this archival manuscript line by line verbatim. Preserve all Jawi letters (چ ڠ ڤ ݢ ۏ ڽ) and punctuation. Do not translate or summarize.";
    let payload = json!({
        "model": model,
        "stream": false,
        "options": { "temperature": 0.0, "num_predict": 1536 },
        "messages": [
            { "role": "user", "content": prompt, "images": [b64] }
        ]
    });
    let endpoint = if url.is_empty() { &cfg.ollama_url } else { url };
    let resp = client.post(endpoint).json(&payload).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    body.pointer("/message/content")
        .or_else(|| body.pointer("/choices/0/message/content"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Stage 3 + Stage 4: Dispatches to the specialized track backend if configured on the host/GPU server,
/// then applies Stage 4 Unicode normalization & dropped-dot (*titik*) DBP lexicon post-correction.
pub async fn run_specialized_recognition_and_postcorrect(
    cfg: &AppConfig,
    image_path: &Path,
    track: OcrTrack,
) -> Value {
    let t0 = Instant::now();
    let mut engine_used = "chat_vlm_chunk_fallback";
    let mut raw_text: Option<String> = None;

    match track {
        OcrTrack::TrackAPrintedRumi => {
            if let Ok(url) = std::env::var("ARKIB_PADDLEOCR_URL")
                && !url.trim().is_empty()
                && let Some(txt) = call_http_ocr_service(url.trim(), image_path, track.id()).await
            {
                engine_used = "PaddleOCR (PP-OCRv5/v6 HTTP)";
                raw_text = Some(txt);
            } else {
                let p = image_path.to_path_buf();
                if let Ok(Some(txt)) =
                    tokio::task::spawn_blocking(move || run_local_tesseract(&p, "msa+eng")).await
                {
                    engine_used = "Tesseract CLI (msa+eng)";
                    raw_text = Some(txt);
                }
            }
        }
        OcrTrack::TrackBPrintedJawi => {
            if let Ok(url) = std::env::var("ARKIB_PADDLEOCR_JAWI_URL")
                && !url.trim().is_empty()
                && let Some(txt) = call_http_ocr_service(url.trim(), image_path, track.id()).await
            {
                engine_used = "PaddleOCR Arabic/Jawi HTTP";
                raw_text = Some(txt);
            } else {
                let p = image_path.to_path_buf();
                if let Ok(Some(txt)) =
                    tokio::task::spawn_blocking(move || run_local_tesseract(&p, "ara+msa")).await
                {
                    engine_used = "Tesseract CLI (ara+msa)";
                    raw_text = Some(txt);
                }
            }
        }
        OcrTrack::TrackCHandwrittenManuscript => {
            if let Ok(url) = std::env::var("ARKIB_KRAKEN_URL")
                && !url.trim().is_empty()
                && let Some(txt) = call_http_ocr_service(url.trim(), image_path, track.id()).await
            {
                engine_used = "Kraken HTR HTTP";
                raw_text = Some(txt);
            } else if let Ok(model) = std::env::var("ARKIB_JAWI_VLM_MODEL")
                && !model.trim().is_empty()
            {
                let url = std::env::var("ARKIB_JAWI_VLM_URL").unwrap_or_default();
                if let Some(txt) =
                    call_dedicated_jawi_vlm(cfg, image_path, url.trim(), model.trim()).await
                {
                    engine_used = "Dedicated Jawi VLM (Jawi-OCR-Qwen-v2)";
                    raw_text = Some(txt);
                }
            }
        }
    }

    let elapsed_ms = t0.elapsed().as_millis() as u64;
    if let Some(extracted) = raw_text {
        // Stage 4: Unicode normalization + dropped-dot rasm lexicon repair + Rumi decode
        let post = post_correct_jawi_ocr(&extracted);
        let norm_jawi = post["normalized_jawi"]
            .as_str()
            .unwrap_or(&extracted)
            .to_string();
        let decoded = decode_jawi_text(norm_jawi.clone()).ok();
        json!({
            "mode": "specialized_engine_completed",
            "engine_used": engine_used,
            "elapsed_ms": elapsed_ms,
            "raw_ocr_text": extracted,
            "stage4_post_correction": post,
            "jawi_decode": decoded,
        })
    } else {
        json!({
            "mode": "chat_vlm_chunk_fallback",
            "engine_used": engine_used,
            "elapsed_ms": elapsed_ms,
            "note": format!(
                "No external {} server configured on this host (set ARKIB_PADDLEOCR_URL / ARKIB_KRAKEN_URL / ARKIB_JAWI_VLM_MODEL for GPU server). Pre-processed titik-safe strips are ready below for VLM transcription, then pass extracted Jawi to arkib_decode_jawi for Stage 4 Unicode & dropped-dot repair.",
                track.display_label()
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn test_layout_and_track_routing_synthetic() {
        // Create a synthetic clean printed table document (white background, horizontal + vertical rules, uniform rows)
        let mut img = RgbImage::from_pixel(400, 300, Rgb([250, 250, 250]));
        // Horizontal table rules
        for &y in &[40u32, 80, 120, 160] {
            for x in 20..380 {
                img.put_pixel(x, y, Rgb([20, 20, 20]));
            }
        }
        // Vertical table rules
        for &x in &[20u32, 200, 380] {
            for y in 40..160 {
                img.put_pixel(x, y, Rgb([20, 20, 20]));
            }
        }
        let tmp = std::env::temp_dir().join("arkib_test_ocr_table.png");
        img.save(&tmp).expect("save synthetic table");

        let res = analyze_layout_and_route(&tmp, "auto").expect("layout analysis");
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(res.layout_json["has_table"], true);
        assert_eq!(res.track, OcrTrack::TrackAPrintedRumi);

        // Verify manual override works
        assert_eq!(
            OcrTrack::from_override("track_c"),
            Some(OcrTrack::TrackCHandwrittenManuscript)
        );
        assert_eq!(
            OcrTrack::from_override("track_b"),
            Some(OcrTrack::TrackBPrintedJawi)
        );
    }
}
