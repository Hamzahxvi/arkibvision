//! 4-Stage Multi-Track Archival OCR / HTR Pipeline (Native Rust)
//!
//! Stage 1: Document Pre-Processing & Layout Analysis
//!   • Deskew estimation + illumination flattening + titik-safe Sauvola + red-ink rubrication check
//!   • Fast Native Rust layout region detector: text lines, tables, marginalia, and stamps/seals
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
use crate::conservation::{classify_image_domain, detect_signboard_roi, is_light_on_dark_crop};
use crate::jawi::{
    decode_jawi_text, extract_hijri_colophon_dates, post_correct_jawi_ocr_guarded,
};
use crate::vision_ops::{
    detect_red_ink_rubrication, encode_image_b64, encode_jpeg, load_rgb_image, sauvola_blend_70_30,
};
use base64::Engine as _;
use image::{DynamicImage, GenericImageView, RgbImage, imageops};
use ort::value::Tensor;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrTrack {
    TrackAPrintedRumi,
    TrackBPrintedJawiShapeOnly,
    TrackCHandwrittenManuscript,
}

impl OcrTrack {
    pub fn id(self) -> &'static str {
        match self {
            Self::TrackAPrintedRumi => "track_a_printed_rumi",
            Self::TrackBPrintedJawiShapeOnly => "printed_jawi_shape_only",
            Self::TrackCHandwrittenManuscript => "track_c_handwritten_manuscript",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::TrackAPrintedRumi => "Track A — Printed Rumi / English / Tables",
            Self::TrackBPrintedJawiShapeOnly => {
                "Track B — Printed Jawi Shape-Only (Requires Kraken / Human Confirmation)"
            }
            Self::TrackCHandwrittenManuscript => "Track C — Handwritten Jawi & Rumi Manuscript",
        }
    }

    pub fn recommended_engine(self) -> &'static str {
        match self {
            Self::TrackAPrintedRumi => "PyMuPDF + ImageMagick + PaddleOCR (PP-OCRv5/v6)",
            Self::TrackBPrintedJawiShapeOnly => {
                "paddleocr-ar-shape-only (Shape-Only Draft -> Route to Kraken Printed-Jawi or Human Review)"
            }
            Self::TrackCHandwrittenManuscript => {
                "ImageMagick (Grayscale, no -lat) + Kraken HTR (blla + .mlmodel) + <0.75 VLM Suggestion"
            }
        }
    }

    pub fn mandatory_toolchain(self) -> Vec<&'static str> {
        match self {
            Self::TrackAPrintedRumi | Self::TrackBPrintedJawiShapeOnly => {
                vec!["PyMuPDF", "ImageMagick", "PaddleOCR"]
            }
            Self::TrackCHandwrittenManuscript => vec!["ImageMagick", "Kraken"],
        }
    }

    /// Fix 6.4: Line strip target height (64 px for Jawi to preserve titik, 48 px for Rumi).
    pub fn target_line_height_px(self) -> u32 {
        match self {
            Self::TrackAPrintedRumi => 48,
            Self::TrackBPrintedJawiShapeOnly | Self::TrackCHandwrittenManuscript => 64,
        }
    }

    /// Fix 6.4: Top/bottom line strip padding (12 px for Jawi dots, 6 px for Rumi).
    pub fn line_strip_pad_y(self) -> usize {
        match self {
            Self::TrackAPrintedRumi => 6,
            Self::TrackBPrintedJawiShapeOnly | Self::TrackCHandwrittenManuscript => 12,
        }
    }

    pub fn from_override(hint: &str) -> Option<Self> {
        let low = hint.trim().to_ascii_lowercase();
        if low.is_empty() || low == "auto" {
            return None;
        }
        if low.contains("track_a") || low == "a" || low.contains("printed_rumi") || low == "rumi" {
            Some(Self::TrackAPrintedRumi)
        } else if low.contains("track_b")
            || low == "b"
            || low.contains("printed_jawi")
            || low.contains("shape_only")
        {
            Some(Self::TrackBPrintedJawiShapeOnly)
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

/// Fix 6.3: Split confidence gates per engine (never a single 0.75 threshold).
/// - Kraken HTR: < 0.75 -> review
/// - PaddleOCR Rumi: < 0.85 -> review
/// - PaddleOCR Arabic shape-only (Track B): ALWAYS review
pub fn line_needs_review(track: OcrTrack, confidence: f64) -> bool {
    match track {
        OcrTrack::TrackBPrintedJawiShapeOnly => true,
        OcrTrack::TrackAPrintedRumi => !confidence.is_finite() || confidence < 0.85,
        OcrTrack::TrackCHandwrittenManuscript => !confidence.is_finite() || confidence < 0.75,
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct SegmentedLine {
    pub line_index: usize,
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
    pub region_type: &'static str,
    pub reading_order: &'static str,
    pub baseline_points: Vec<(u32, u32)>,
    pub baseline_waviness_px: f64,
}

#[derive(Debug, Clone)]
pub struct LayoutAndRoutingResult {
    pub layout_json: Value,
    pub track: OcrTrack,
    pub routing_json: Value,
    pub segmented_lines: Vec<SegmentedLine>,
}

/// Stage 5 (Native Rust, < 1 ms/line): Baseline dewarp ONLY (no second global deskew!).
/// Flattens a wavy handwritten baseline into a straight horizontal strip using piecewise linear
/// vertical column shifting along `baseline_points`, with 12 px top/bottom padding for Jawi *titik*
/// (6 px for Rumi), then rescales to 64 px (Jawi) or 48 px (Rumi) while preserving aspect ratio.
pub fn dewarp_and_normalize_line_strip(
    img: &RgbImage,
    line: &SegmentedLine,
    target_height: u32,
) -> RgbImage {
    let (img_w, img_h) = img.dimensions();
    let pad_y = if line.reading_order == "RTL" || target_height >= 64 {
        12usize
    } else {
        6usize
    };
    let x0 = line.x0.min(img_w.saturating_sub(1) as usize);
    let x1 = line.x1.max(x0 + 1).min(img_w as usize);
    let y0 = line.y0.saturating_sub(pad_y);
    let y1 = (line.y1 + pad_y).min(img_h as usize).max(y0 + 1);
    let strip_w = (x1 - x0).max(1) as u32;
    let strip_h = (y1 - y0).max(1) as u32;

    // Median baseline y as target straight reference
    let mut ys: Vec<u32> = line.baseline_points.iter().map(|&(_, y)| y).collect();
    ys.sort_unstable();
    let ref_y = if ys.is_empty() {
        ((y0 + y1) / 2) as f64
    } else {
        f64::from(ys[ys.len() / 2])
    };

    // Sample background fill color from top-left corner of line box
    let bg = *img.get_pixel(x0 as u32, y0 as u32);
    let mut dewarped = RgbImage::from_pixel(strip_w, strip_h, bg);

    for dx in 0..strip_w {
        let gx = x0 as u32 + dx;
        let local_base_y = interpolate_baseline_y(&line.baseline_points, gx, ref_y);
        let shift = (local_base_y - ref_y).round() as i32;
        for dy in 0..strip_h {
            let src_y = y0 as i32 + dy as i32 + shift;
            if src_y >= 0 && (src_y as u32) < img_h {
                dewarped.put_pixel(dx, dy, *img.get_pixel(gx, src_y as u32));
            }
        }
    }

    let safe_target_h = target_height.clamp(32, 128);
    if strip_h == safe_target_h {
        return dewarped;
    }
    let scale = f64::from(safe_target_h) / f64::from(strip_h);
    let new_w = ((f64::from(strip_w) * scale).round() as u32).clamp(16, 4096);
    imageops::resize(&dewarped, new_w, safe_target_h, imageops::FilterType::CatmullRom)
}

fn interpolate_baseline_y(points: &[(u32, u32)], x: u32, fallback: f64) -> f64 {
    if points.is_empty() {
        return fallback;
    }
    if x <= points[0].0 {
        return f64::from(points[0].1);
    }
    let last = points[points.len() - 1];
    if x >= last.0 {
        return f64::from(last.1);
    }
    for win in points.windows(2) {
        let (x0, y0) = win[0];
        let (x1, y1) = win[1];
        if x >= x0 && x <= x1 {
            let span = x1.saturating_sub(x0).max(1) as f64;
            let t = f64::from(x - x0) / span;
            return f64::from(y0) + t * (f64::from(y1) - f64::from(y0));
        }
    }
    fallback
}

/// Evaluates whether a Kraken HTR line confidence score should trigger Stage 5 GPU VLM fallback.
#[allow(dead_code)]
pub fn should_trigger_vlm_fallback(confidence: f64, threshold: f64) -> bool {
    confidence.is_finite() && confidence < threshold
}

/// Stages 1 & 2 (Native Rust, < 40 ms on CPU):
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

    // 8. Stage 2 Track Decision (Domain-Aware: natural_scene_photo NEVER routes to handwritten manuscript)
    let domain = classify_image_domain(&work);
    let (track, confidence, rationale) = if let Some(forced) = OcrTrack::from_override(track_override)
    {
        (
            forced,
            1.0_f64,
            format!("Manual track override selected: {}", forced.display_label()),
        )
    } else if domain.is_natural_scene {
        // Outdoor / signboard photo: beige signboards & outdoor foliage trigger false aged_paper_pct
        // and rubrication cues, so NEVER route natural_scene_photo to TrackCHandwrittenManuscript.
        if diacritic_dot_ratio > 0.38 && cursive_span_ratio > 0.030 {
            (
                OcrTrack::TrackBPrintedJawiShapeOnly,
                0.82_f64,
                format!(
                    "Natural scene photo (signboard/outdoor) with Jawi script cues — bypassed handwritten manuscript track (aged_paper={:.0}%, titik_ratio={:.2})",
                    aged_paper_ratio * 100.0,
                    diacritic_dot_ratio
                ),
            )
        } else {
            (
                OcrTrack::TrackAPrintedRumi,
                0.84_f64,
                format!(
                    "Natural scene photo (signboard/outdoor) — bypassed handwritten manuscript track (aged_paper={:.0}%, rubrication={})",
                    aged_paper_ratio * 100.0,
                    has_rubrication
                ),
            )
        }
    } else {
        // Heuristic scoring across Tracks A / B / C for archival manuscripts & documents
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
                OcrTrack::TrackBPrintedJawiShapeOnly,
                printed_jawi_score.min(0.92),
                format!(
                    "Printed Jawi/Arabic script cues detected -> shape-only draft (titik_ratio={:.2}, cursive_ratio={:.3}, uniform_lines_cv={:.2})",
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

    // 9. Stage 2 Curved Baseline Tracing, Region Tagging (matan / marginalia / colophon) & RTL/LTR Ordering
    let reading_order = match track {
        OcrTrack::TrackAPrintedRumi => "LTR",
        OcrTrack::TrackBPrintedJawiShapeOnly | OcrTrack::TrackCHandwrittenManuscript => "RTL",
    };

    let mut raw_spans: Vec<(usize, usize, usize, usize)> = Vec::new();
    for &(y0, y1) in &line_bands {
        let mut min_x = w_usize;
        let mut max_x = 0usize;
        for y in y0..y1 {
            let row_off = y * w_usize;
            for x in 0..w_usize {
                if ink[row_off + x] {
                    if x < min_x {
                        min_x = x;
                    }
                    if x > max_x {
                        max_x = x;
                    }
                }
            }
        }
        if min_x < max_x {
            raw_spans.push((min_x, y0, max_x + 1, y1));
        }
    }

    let mut widths: Vec<usize> = raw_spans.iter().map(|&(x0, _, x1, _)| x1 - x0).collect();
    widths.sort_unstable();
    let median_line_w = widths.get(widths.len() / 2).copied().unwrap_or(w_usize / 2).max(1);
    let margin_limit = (w_usize * 18) / 100;

    let mut segmented_lines: Vec<SegmentedLine> = Vec::new();
    let mut has_colophon = false;
    let mut max_waviness = 0.0_f64;

    for (idx, &(x0, y0, x1, y1)) in raw_spans.iter().enumerate() {
        let span_w = (x1 - x0).max(1);
        let y_mid_ratio = ((y0 + y1) as f64 * 0.5) / (h_usize.max(1) as f64);
        let x_mid_ratio = ((x0 + x1) as f64 * 0.5) / (w_usize.max(1) as f64);

        let region_type = if x1 <= margin_limit || x0 >= w_usize.saturating_sub(margin_limit) {
            "marginalia"
        } else if y_mid_ratio >= 0.76
            && (span_w as f64) < (median_line_w as f64) * 0.70
            && (0.28..=0.72).contains(&x_mid_ratio)
        {
            has_colophon = true;
            "colophon"
        } else {
            "matan"
        };

        // Trace curved baseline polyline across up to 8 horizontal slices
        let slices = 8usize.min(span_w).max(1);
        let slice_w = (span_w as f64) / (slices as f64);
        let mut baseline_points: Vec<(u32, u32)> = Vec::with_capacity(slices);
        for s in 0..slices {
            let sx0 = x0 + ((s as f64) * slice_w).floor() as usize;
            let sx1 = (x0 + (((s + 1) as f64) * slice_w).ceil() as usize).min(x1);
            let mut sum_y = 0u64;
            let mut cnt = 0u64;
            for y in y0..y1 {
                let row_off = y * w_usize;
                for x in sx0..sx1 {
                    if ink[row_off + x] {
                        sum_y += y as u64;
                        cnt += 1;
                    }
                }
            }
            if cnt > 0 {
                let cx = ((sx0 + sx1) / 2) as u32;
                let cy = (sum_y as f64 / cnt as f64).round() as u32;
                baseline_points.push((cx, cy));
            }
        }
        let waviness = if baseline_points.len() >= 2 {
            let mean_y = baseline_points.iter().map(|&(_, y)| f64::from(y)).sum::<f64>()
                / baseline_points.len() as f64;
            let var = baseline_points
                .iter()
                .map(|&(_, y)| (f64::from(y) - mean_y).powi(2))
                .sum::<f64>()
                / baseline_points.len() as f64;
            var.sqrt()
        } else {
            0.0
        };
        if waviness > max_waviness {
            max_waviness = waviness;
        }

        segmented_lines.push(SegmentedLine {
            line_index: idx,
            x0,
            y0,
            x1,
            y1,
            region_type,
            reading_order,
            baseline_points,
            baseline_waviness_px: (waviness * 100.0).round() / 100.0,
        });
    }

    // Order lines: matan -> colophon -> marginalia (top-to-bottom within each group)
    segmented_lines.sort_by_key(|l| {
        let grp = match l.region_type {
            "matan" => 0u8,
            "colophon" => 1u8,
            _ => 2u8,
        };
        (grp, l.y0)
    });
    for (i, line) in segmented_lines.iter_mut().enumerate() {
        line.line_index = i;
    }

    let target_strip_h: u32 = track.target_line_height_px();

    let mut regions = Vec::new();
    regions.push(json!({
        "type": "text_lines",
        "count": segmented_lines.len(),
        "median_line_height_px": mean_lh.round() as u32,
        "reading_order": reading_order,
    }));
    if has_colophon {
        regions.push(json!({
            "type": "colophon",
            "note": "Tapered closing colophon block detected at bottom of folio",
        }));
    }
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
    let signboard_roi = if domain.is_natural_scene {
        detect_signboard_roi(&work)
    } else {
        None
    };
    let signboard_polarity_inverted = signboard_roi.is_some_and(|(sx0, sy0, sx1, sy1)| {
        let crop = image::imageops::crop_imm(
            &work,
            sx0,
            sy0,
            (sx1 - sx0 + 1).max(1),
            (sy1 - sy0 + 1).max(1),
        )
        .to_image();
        is_light_on_dark_crop(&crop)
    });

    let layout_json = json!({
        "engine": "Native Rust Layout, Domain Gate, Curved-Baseline & Dewarp Analyzer",
        "image_domain": if domain.is_natural_scene { "natural_scene_photo" } else { "archival_manuscript" },
        "domain_gate_rationale": domain.rationale,
        "signboard_roi_bbox": signboard_roi.map(|(a, b, c, d)| [a, b, c, d]),
        "signboard_polarity_inverted_for_ocr": signboard_polarity_inverted,
        "dual_track_strategy": if domain.is_natural_scene {
            json!({
                "track_1_text_extraction": "Crop-First Signboard ROI (+10% pad) -> Polarity Invert (-negate if white-on-dark) -> PaddleOCR (Arabic/Jawi + Latin) -> Bilingual Jawi-Rumi Cross-Check",
                "track_2_scene_and_objects": "Full-Frame Qwen3-VL Context + YuNet Face/Object Extraction (keeps full photo natural, zero manuscript binarization)"
            })
        } else {
            json!({
                "track_1_text_extraction": "PyMuPDF / Archival-Safe ImageMagick -> Layout/Baseline Segmentation -> PaddleOCR (Printed) or Kraken blla+.mlmodel (Handwritten) -> Titik FST & DBP Gate",
                "track_2_archival_elements": "Red-Ink Rubrication + Marginalia + Colophon + Stamp/Seal Isolation"
            })
        },
        "original_dimensions": [orig_w, orig_h],
        "text_line_count": segmented_lines.len(),
        "reading_order": reading_order,
        "has_table": has_table,
        "has_marginalia": has_marginalia,
        "has_colophon": has_colophon,
        "has_stamps_or_seals": has_stamps_or_seals,
        "has_rubrication": has_rubrication,
        "rubrication_red_pct": (red_pct * 100.0).round() / 100.0,
        "aged_paper_pct": (aged_paper_ratio * 1000.0).round() / 10.0,
        "max_baseline_waviness_px": (max_waviness * 100.0).round() / 100.0,
        "dewarped_strip_target_height_px": target_strip_h,
        "regions": regions,
        "elapsed_ms": elapsed_ms,
    });

    let routing_json = json!({
        "selected_track": track.id(),
        "track_label": track.display_label(),
        "reading_order": reading_order,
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
        segmented_lines,
    })
}

/// PaddleOCR HTTP call with `PP-DocLayout`, `use_textline_orientation` (Rumi), and `lang="ar"` RTL (Jawi).
async fn call_paddleocr_service(url: &str, image_path: &Path, track: OcrTrack) -> Option<String> {
    let p = image_path.to_path_buf();
    let b64 = tokio::task::spawn_blocking(move || encode_image_b64(&p, 2048))
        .await
        .ok()?
        .ok()?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .ok()?;
    let is_jawi = track == OcrTrack::TrackBPrintedJawiShapeOnly;
    let payload = json!({
        "image_base64": b64,
        "track": track.id(),
        "use_doc_layout": true,
        "layout_model": "PP-DocLayout",
        "use_textline_orientation": !is_jawi,
        "lang": if is_jawi { "ar" } else { "en" },
        "reading_order": if is_jawi { "RTL" } else { "LTR" },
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

struct KrakenHtrLine {
    text: String,
    confidence: f64,
    polygon: Option<Value>,
}

struct KrakenHtrResponse {
    joined_text: String,
    lines: Vec<KrakenHtrLine>,
    alto_xml: Option<String>,
}

/// Kraken `blla` + CRNN `.mlmodel` HTTP service call:
/// - Sends dual-branch ImageMagick strips (`branch_a_recognition_b64` grayscale + `branch_b_segmentation_b64` adaptive `-lat 30x30-12%`)
/// - Enforces explicit reading direction (`horizontal-rl` with `bidi_reordering="L"` for Jawi, `horizontal-lr` for Rumi)
/// - Requests `ALTO/PageXML` coordinates and per-line `confidences` for `< 0.75` human verification / VLM fallback
async fn call_kraken_htr_service(
    url: &str,
    branch_a_path: &Path,
    branch_b_path: &Path,
    checkpoint_model: &str,
    is_rtl: bool,
    line_height: u32,
) -> Option<KrakenHtrResponse> {
    let pa = branch_a_path.to_path_buf();
    let pb = branch_b_path.to_path_buf();
    let (b64_a, b64_b) = tokio::task::spawn_blocking(move || {
        let a = encode_image_b64(&pa, 2048).ok()?;
        let b = if pb == pa {
            a.clone()
        } else {
            encode_image_b64(&pb, 2048).unwrap_or_else(|_| a.clone())
        };
        Some((a, b))
    })
    .await
    .ok()??;
    let timeout_secs = crate::orchestrator::configured_kraken_timeout_secs();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .build()
        .ok()?;
    let text_direction = if is_rtl {
        "horizontal-rl"
    } else {
        "horizontal-lr"
    };
    // Fix 6.2: Remove forced bidi_reordering="L" for Jawi! Keep text_direction="horizontal-rl"
    // for line direction only so embedded Hijri years like ١٢٥٠ are NEVER reversed.
    let payload = json!({
        "image_base64": b64_a,
        "branch_a_recognition_b64": b64_a,
        "branch_b_segmentation_b64": b64_b,
        "model": checkpoint_model,
        "segmenter": "blla",
        "baseline": true,
        "text_direction": text_direction,
        "bidi_reordering": false,
        "suppress_borders_and_seals": true,
        "line_height": line_height,
        "return_alto_xml": true,
    });
    let body: Value = match tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs),
        async {
            let resp = client
                .post(url)
                .json(&payload)
                .send()
                .await
                .map_err(|e| format!("connection/request error: {e}"))?;
            let status = resp.status();
            if !status.is_success() {
                return Err(format!("HTTP {status}"));
            }
            resp.json::<Value>()
                .await
                .map_err(|e| format!("JSON decode error: {e}"))
        },
    )
    .await
    {
        Ok(Ok(val)) => val,
        Ok(Err(reason)) => {
            eprintln!("[WARN][kraken_fallback] Kraken HTR service {url} failed ({reason}); escalating to VLM fallback");
            crate::orchestrator::trace_push(
                "kraken_fallback",
                format!("Kraken HTR unavailable ({reason}) — escalating to local jawi-ocr-qwen-v2"),
                "adapt",
            );
            return None;
        }
        Err(_) => {
            eprintln!("[WARN][kraken_fallback] Kraken HTR service {url} timed out after {timeout_secs}s; escalating to VLM fallback");
            crate::orchestrator::trace_push(
                "kraken_fallback",
                format!("Kraken HTR timed out after {timeout_secs}s — escalating to local jawi-ocr-qwen-v2"),
                "adapt",
            );
            return None;
        }
    };
    let alto_xml = body
        .get("alto_xml")
        .or_else(|| body.get("pagexml"))
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty());

    let mut parsed_lines: Vec<KrakenHtrLine> = Vec::new();
    if let Some(arr) = body.get("lines").and_then(Value::as_array) {
        for item in arr {
            let txt = item
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let conf = item
                .get("confidence")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let polygon = item
                .get("polygon")
                .or_else(|| item.get("boundary"))
                .cloned();
            if !txt.is_empty() {
                parsed_lines.push(KrakenHtrLine {
                    text: txt,
                    confidence: conf,
                    polygon,
                });
            }
        }
    }
    if !parsed_lines.is_empty() {
        let joined = parsed_lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        return Some(KrakenHtrResponse {
            joined_text: joined,
            lines: parsed_lines,
            alto_xml,
        });
    }
    let fallback_txt = body
        .get("text")
        .or_else(|| body.get("transcription"))
        .or_else(|| body.get("result"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    Some(KrakenHtrResponse {
        joined_text: fallback_txt,
        lines: Vec::new(),
        alto_xml,
    })
}

/// Auto-resolve local Kraken 7.3 HTR endpoint & fine-tuned Jawi model:
/// 1. Explicit `ARKIB_KRAKEN_URL` / `ARKIB_KRAKEN_JAWI_MODEL`, OR
/// 2. Auto-detect `models/best_0.9974.safetensors` / `models/jawi_arkib_best.*` with `http://127.0.0.1:8011/htr`.
fn resolve_kraken_service_and_model() -> Option<(String, String)> {
    let env_url = std::env::var("ARKIB_KRAKEN_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_model = std::env::var("ARKIB_KRAKEN_JAWI_MODEL")
        .or_else(|_| std::env::var("ARKIB_KRAKEN_RUMI_MODEL"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let local_model = env_model.or_else(|| {
        for cand in [
            "models/jawi_arkib_best.safetensors",
            "models/best_0.9974.safetensors",
            "models/jawi_arkib_best.mlmodel",
        ] {
            if Path::new(cand).is_file() {
                return Some(cand.to_string());
            }
        }
        None
    });

    match (env_url, local_model) {
        (Some(u), Some(m)) => Some((u, m)),
        (Some(u), None) => Some((u, "budaya-lab/Jawi-OCR-Kraken-v1".to_string())),
        (None, Some(m)) => Some(("http://127.0.0.1:8011/htr".to_string(), m)),
        (None, None) => None,
    }
}

/// Auto-resolve `budaya-lab/Jawi-OCR-Qwen-v2` model name:
/// 1. Explicit `ARKIB_JAWI_VLM_MODEL` env var (e.g. `jawi-ocr-qwen-v2`), OR
/// 2. Auto-detect `jawi-ocr-qwen-v2` in local Ollama `/api/tags` so zero manual env setup is needed.
pub async fn resolve_jawi_vlm_model(cfg: &AppConfig) -> Option<String> {
    if let Ok(m) = std::env::var("ARKIB_JAWI_VLM_MODEL") {
        let trimmed = m.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let tags_url = cfg.ollama_url.replace("/api/chat", "/api/tags");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .ok()?;
    let resp = client.get(&tags_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let models = body.get("models")?.as_array()?;
    for item in models {
        if let Some(name) = item.get("name").and_then(Value::as_str) {
            let low = name.to_ascii_lowercase();
            if low.starts_with("jawi-ocr-qwen-v2") || low.contains("jawi-ocr-qwen") {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// Optional dedicated Jawi VLM endpoint (`budaya-lab/Jawi-OCR-Qwen-v2` via Ollama / OpenAI-compatible API).
async fn call_dedicated_jawi_vlm_b64(
    cfg: &AppConfig,
    b64: &str,
    url: &str,
    model: &str,
    single_line: bool,
) -> Option<String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .ok()?;
    let prompt = if single_line {
        "Transcribe this single dewarped archival manuscript line verbatim in pure unvocalized Jawi ONLY (NO Arabic harakat/baris marks). Preserve all Jawi letters (چ ڠ ڤ ݢ ۏ ڽ) and punctuation. Output only the transcribed line."
    } else {
        "Transcribe all visible Jawi and Rumi text line by line verbatim in pure unvocalized Jawi ONLY (NO Arabic harakat/baris marks). Preserve all Jawi letters (چ ڠ ڤ ݢ ۏ ڽ) and punctuation. Do not translate or summarize."
    };
    let payload = json!({
        "model": model,
        "stream": false,
        "think": false,
        "keep_alive": "10m",
        "options": { "temperature": 0.0, "num_predict": if single_line { 256 } else { 1536 } },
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
        .map(|s| crate::jawi::strip_arabic_harakat(s).trim().to_string())
        .filter(|s| !s.is_empty())
}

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
    call_dedicated_jawi_vlm_b64(cfg, &b64, url, model, false).await
}

/// Configured timeout (seconds) for external OCR/HTR/vision child processes
/// (`ARKIB_SUBPROCESS_TIMEOUT_SECS`, default `45`s, clamped `5..=300`).
pub fn configured_subprocess_timeout_secs() -> u64 {
    std::env::var("ARKIB_SUBPROCESS_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(45)
        .clamp(5, 300)
}

/// Executes a blocking child process (`ImageMagick`, `PyMuPDF`, `PaddleOCR`, `Real-ESRGAN`, etc.)
/// with a strict wall-clock timeout. If the child hangs past `timeout_secs`, it is forcibly killed
/// and reaped so zombie processes never accumulate.
pub fn run_command_with_timeout(
    mut cmd: Command,
    timeout_secs: u64,
    label: &str,
) -> Result<std::process::Output, String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{label} spawn failed: {e}"))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stdout_pipe.take() {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = stderr_pipe.take() {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(1));
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    eprintln!("[WARN][subprocess_timeout] {label} exceeded {timeout_secs}s and was killed");
                    return Err(format!("{label} timed out after {timeout_secs}s and was killed"));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{label} wait error: {e}"));
            }
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Fix 1: ImageMagick OCR Pre-Processing Profile split by zone type:
/// - Printed Rumi (`allow_lat = true`): `-density 300 -colorspace sRGB -alpha off -auto-orient -deskew 40% -lat 25x25-10%`
/// - Any Jawi zone (`allow_lat = false`): FORBIDDEN to use `-lat`, `-threshold`, or heavy `-sharpen`!
///   Outputs grayscale only: `-colorspace Gray -auto-orient -deskew 40% -normalize -sharpen 0x0.5`
pub fn preprocess_ocr_with_imagemagick(image_path: &Path, allow_lat: bool) -> (PathBuf, &'static str) {
    let bin = std::env::var("ARKIB_IMAGEMAGICK_BIN").unwrap_or_else(|_| "magick".to_string());
    let out_path = std::env::temp_dir().join(format!(
        "arkib_im_ocr_{}_{}.png",
        if allow_lat { "rumi" } else { "jawi_gray" },
        std::process::id()
    ));
    let mut cmd = Command::new(&bin);
    if allow_lat {
        cmd.arg("-density")
            .arg("300")
            .arg(image_path)
            .arg("-colorspace")
            .arg("sRGB")
            .arg("-alpha")
            .arg("off")
            .arg("-auto-orient")
            .arg("-deskew")
            .arg("40%")
            .arg("-lat")
            .arg("25x25-10%")
            .arg(&out_path);
    } else {
        cmd.arg(image_path)
            .arg("-colorspace")
            .arg("Gray")
            .arg("-auto-orient")
            .arg("-deskew")
            .arg("40%")
            .arg("-normalize")
            .arg("-sharpen")
            .arg("0x0.5")
            .arg(&out_path);
    }
    if let Ok(output) = run_command_with_timeout(
        cmd,
        configured_subprocess_timeout_secs(),
        "ImageMagick OCR preprocess",
    ) && output.status.success()
        && out_path.is_file()
    {
        return (
            out_path,
            if allow_lat {
                "ImageMagick CLI Printed Rumi (-density 300 -deskew 40% -lat 25x25-10%)"
            } else {
                "ImageMagick CLI Jawi Grayscale (-colorspace Gray -deskew 40% -normalize -sharpen 0x0.5; NO -lat)"
            },
        );
    }
    (
        image_path.to_path_buf(),
        "Native Rust fallback (install ImageMagick 'magick' or set ARKIB_IMAGEMAGICK_BIN)",
    )
}

/// Fix 1: HTR Dual-Branch ImageMagick Preparation (ZERO `-lat`, ZERO `-threshold` on Jawi!):
/// - Branch A (Kraken Recognition): `-colorspace Gray -auto-orient -deskew 40% -normalize -sharpen 0x0.5`
/// - Branch B (Kraken `blla` Segmentation): Grayscale only (`-colorspace Gray -auto-orient -deskew 40% -normalize`),
///   letting Kraken / line-level Sauvola handle binarization safely without erasing Jawi *titik*.
pub fn prepare_htr_dual_branch_imagemagick(image_path: &Path) -> (PathBuf, PathBuf, &'static str) {
    let bin = std::env::var("ARKIB_IMAGEMAGICK_BIN").unwrap_or_else(|_| "magick".to_string());
    let pid = std::process::id();
    let branch_a = std::env::temp_dir().join(format!("arkib_im_htr_gray_a_{pid}.png"));
    let branch_b = std::env::temp_dir().join(format!("arkib_im_htr_gray_b_{pid}.png"));

    let mut cmd_a = Command::new(&bin);
    cmd_a
        .arg(image_path)
        .arg("-colorspace")
        .arg("Gray")
        .arg("-auto-orient")
        .arg("-deskew")
        .arg("40%")
        .arg("-normalize")
        .arg("-sharpen")
        .arg("0x0.5")
        .arg(&branch_a);
    let ok_a = run_command_with_timeout(
        cmd_a,
        configured_subprocess_timeout_secs(),
        "ImageMagick HTR Branch A",
    )
    .is_ok_and(|o| o.status.success() && branch_a.is_file());

    let mut cmd_b = Command::new(&bin);
    cmd_b
        .arg(image_path)
        .arg("-colorspace")
        .arg("Gray")
        .arg("-auto-orient")
        .arg("-deskew")
        .arg("40%")
        .arg("-normalize")
        .arg(&branch_b);
    let ok_b = run_command_with_timeout(
        cmd_b,
        configured_subprocess_timeout_secs(),
        "ImageMagick HTR Branch B",
    )
    .is_ok_and(|o| o.status.success() && branch_b.is_file());

    if ok_a && ok_b {
        return (
            branch_a,
            branch_b,
            "ImageMagick HTR Grayscale-Only (Branch A -sharpen 0x0.5 + Branch B Grayscale; NO -lat, single Stage-2 deskew)",
        );
    }
    let _ = std::fs::remove_file(&branch_a);
    let _ = std::fs::remove_file(&branch_b);
    (
        image_path.to_path_buf(),
        image_path.to_path_buf(),
        "Native Rust fallback (install ImageMagick 'magick' or set ARKIB_IMAGEMAGICK_BIN)",
    )
}

/// Fix 6.1: Rejects garbled / tofu / Private-Use-Area font encodings from `page.get_text("blocks")`
/// so broken PDF text layers never slip through the Zero-OCR Fast Path.
pub fn is_garbled_or_tofu_text(s: &str) -> bool {
    let total = s.chars().filter(|c| !c.is_whitespace()).count();
    if total < 8 {
        return true;
    }
    let bad = s
        .chars()
        .filter(|&c| {
            c == '\u{FFFD}'
                || ('\u{E000}'..='\u{F8FF}').contains(&c)
                || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        })
        .count();
    (bad as f64 / total as f64) > 0.03
}

enum PyMuPdfOutcome {
    NativeTextFastPath(String, &'static str),
    ImagePath(PathBuf, &'static str),
}

/// Stage 1 OCR Gate — PyMuPDF (`fitz`) Native Text & Embedded Image Gate (`ARKIB_PYMUPDF_URL`):
/// 1. Checks `page.get_text("blocks")` first AND validates against tofu/garbled glyphs (`is_garbled_or_tofu_text`).
/// 2. For scanned pages, extracts raw embedded images (`page.get_images()`); if effective DPI < 250,
///    re-renders cleanly with PyMuPDF at 300 DPI.
async fn run_pymupdf_gate_if_pdf(input_path: &Path) -> PyMuPdfOutcome {
    let is_pdf = input_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if !is_pdf {
        return PyMuPdfOutcome::ImagePath(
            input_path.to_path_buf(),
            "not_a_pdf (PyMuPDF gate active for PDF inputs)",
        );
    }
    if let Ok(url) = std::env::var("ARKIB_PYMUPDF_URL")
        && !url.trim().is_empty()
        && let Ok(bytes) = std::fs::read(input_path)
    {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        if let Ok(client) = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            && let Ok(resp) = client
                .post(url.trim())
                .json(&json!({
                    "pdf_base64": b64,
                    "check_native_text": true,
                    "extract_embedded_images": true,
                    "min_dpi": 250,
                    "fallback_render_dpi": 300,
                    "page": 0
                }))
                .send()
                .await
            && resp.status().is_success()
            && let Ok(body) = resp.json::<Value>().await
        {
            if let Some(native_txt) = body
                .get("native_text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| s.len() >= 12 && !is_garbled_or_tofu_text(s))
            {
                return PyMuPdfOutcome::NativeTextFastPath(
                    native_txt.to_string(),
                    "PyMuPDF Zero-OCR Fast Path (page.get_text blocks; tofu-checked)",
                );
            }
            if let Some(img_b64) = body.get("image_base64").and_then(Value::as_str)
                && let Ok(png_bytes) = base64::engine::general_purpose::STANDARD.decode(img_b64)
            {
                let out_path =
                    std::env::temp_dir().join(format!("arkib_pymupdf_{}.png", std::process::id()));
                if std::fs::write(&out_path, png_bytes).is_ok() {
                    let rerendered = body
                        .get("effective_dpi")
                        .and_then(Value::as_f64)
                        .is_some_and(|d| d < 250.0);
                    return PyMuPdfOutcome::ImagePath(
                        out_path,
                        if rerendered {
                            "PyMuPDF 300 DPI Re-Render (embedded image DPI < 250)"
                        } else {
                            "PyMuPDF Raw Embedded Image Extract (page.get_images >= 250 DPI)"
                        },
                    );
                }
            }
        }
    }
    PyMuPdfOutcome::ImagePath(
        input_path.to_path_buf(),
        "PyMuPDF service not configured (set ARKIB_PYMUPDF_URL on server)",
    )
}

/// Stages 4–6: Strictly enforces mandatory toolchain:
/// - OCR (Track A & B): PyMuPDF Native Text/Image Gate + Archival-Safe ImageMagick + PaddleOCR (`PP-DocLayout`)
/// - HTR (Track C): Dual-Branch ImageMagick + Kraken `blla` (`horizontal-rl`/`horizontal-lr`) + `.mlmodel`
///   + `< 0.75` Confidence Gate (`low_confidence_lines` for Canvas human verification + optional VLM fallback)
///   + `ALTO/PageXML` polygon retention + Stage 6 Unicode, *titik* DBP FST & Hijri colophon extraction.
pub async fn run_specialized_recognition_and_postcorrect(
    cfg: &AppConfig,
    image_path: &Path,
    track: OcrTrack,
    segmented_lines: &[SegmentedLine],
) -> Value {
    let t0 = Instant::now();
    let is_htr = track == OcrTrack::TrackCHandwrittenManuscript;
    let target_strip_h: u32 = track.target_line_height_px();

    // Stage 1 OCR Fast Path: PyMuPDF native text gate before any rasterization
    let (pdf_resolved_path, pymupdf_status) = match run_pymupdf_gate_if_pdf(image_path).await {
        PyMuPdfOutcome::NativeTextFastPath(native_txt, status_lbl) => {
            let post = post_correct_jawi_ocr_guarded(&native_txt, 0.95, false);
            let norm_jawi = post["jawi_normalized"]
                .as_str()
                .unwrap_or(&native_txt)
                .to_string();
            let decoded = decode_jawi_text(norm_jawi.clone()).ok();
            let colophon_dates = extract_hijri_colophon_dates(&norm_jawi);
            return json!({
                "mode": "pymupdf_zero_ocr_fast_path",
                "mandatory_toolchain": track.mandatory_toolchain(),
                "pymupdf_status": status_lbl,
                "imagemagick_status": "skipped (native selectable PDF text)",
                "engine_used": "PyMuPDF Native Text Fast Path (Zero-OCR)",
                "elapsed_ms": t0.elapsed().as_millis() as u64,
                "raw_ocr_text": native_txt,
                "stage6_post_correction": post,
                "stage6_colophon_hijri_dates": colophon_dates,
                "jawi_decode": decoded,
            });
        }
        PyMuPdfOutcome::ImagePath(p, st) => (p, st),
    };

    // Stage 3: DocLayout-YOLO ONNX zone detection + 10 px box padding + Stage-3 Seal/Rubrication Masking
    // & Marginalia Overlap (> 30%) Guard BEFORE Stage 4 Kraken/PaddleOCR!
    let stage3_zones = detect_page_zones(cfg, &pdf_resolved_path, track, segmented_lines);
    let (htr_masked_input, seal_masked_in_stage3, overlap_review) =
        prepare_stage3_seal_mask_and_overlap_guard(&pdf_resolved_path, &stage3_zones);

    // Stage 2: ImageMagick Preparation (single global deskew here; NO -lat on any Jawi path!)
    let p_for_im = htr_masked_input.clone();
    let allow_lat = track == OcrTrack::TrackAPrintedRumi;
    let (branch_a_path, branch_b_path, imagemagick_status) = if is_htr {
        tokio::task::spawn_blocking(move || prepare_htr_dual_branch_imagemagick(&p_for_im))
            .await
            .unwrap_or_else(|_| {
                (
                    htr_masked_input.clone(),
                    htr_masked_input.clone(),
                    "Native Rust fallback",
                )
            })
    } else {
        let (p_out, st) = tokio::task::spawn_blocking(move || {
            preprocess_ocr_with_imagemagick(&p_for_im, allow_lat)
        })
        .await
        .unwrap_or_else(|_| (htr_masked_input.clone(), "Native Rust fallback"));
        (p_out.clone(), p_out, st)
    };

    let mut engine_used = "chat_vlm_chunk_fallback";
    let mut raw_text: Option<String> = None;
    let mut stage5_vlm_suggestions = 0usize;
    let mut low_confidence_lines: Vec<Value> = Vec::new();
    let mut alto_xml: Option<String> = None;
    let mut alto_line_coordinates: Vec<Value> = Vec::new();

    match track {
        OcrTrack::TrackAPrintedRumi => {
            if let Ok(url) = std::env::var("ARKIB_PADDLEOCR_URL")
                && !url.trim().is_empty()
                && let Some(txt) = call_paddleocr_service(url.trim(), &branch_a_path, track).await
            {
                engine_used = "PyMuPDF + ImageMagick + PaddleOCR (PP-DocLayout + PP-OCRv5/v6)";
                raw_text = Some(txt);
            }
        }
        OcrTrack::TrackBPrintedJawiShapeOnly => {
            // Fix 2: Prefer fine-tuned Kraken Jawi model (zero hallucination) over PaddleOCR Arabic shape-only!
            if let Some((url, checkpoint)) = resolve_kraken_service_and_model()
                && let Some(kresp) = call_kraken_htr_service(
                    url.trim(),
                    &branch_a_path,
                    &branch_b_path,
                    &checkpoint,
                    true,
                    target_strip_h,
                )
                .await
            {
                engine_used = "ImageMagick Grayscale + Kraken blla & CRNN (jawi_arkib_best.safetensors)";
                alto_xml = kresp.alto_xml;
                raw_text = Some(kresp.joined_text);
            } else if let Ok(url) = std::env::var("ARKIB_PADDLEOCR_JAWI_URL")
                .or_else(|_| std::env::var("ARKIB_PADDLEOCR_URL"))
                && !url.trim().is_empty()
                && let Some(txt) = call_paddleocr_service(url.trim(), &branch_a_path, track).await
            {
                engine_used = "paddleocr-ar-shape-only";
                raw_text = Some(txt);
            } else if let Some(model) = resolve_jawi_vlm_model(cfg).await {
                let url = std::env::var("ARKIB_JAWI_VLM_URL").unwrap_or_default();
                if let Some(txt) =
                    call_dedicated_jawi_vlm(cfg, &branch_a_path, url.trim(), model.trim()).await
                {
                    engine_used = "ImageMagick + Jawi-OCR-Qwen-v2 (Suggestion Mode)";
                    raw_text = Some(txt);
                }
            }
        }
        OcrTrack::TrackCHandwrittenManuscript => {
            if let Some((url, checkpoint)) = resolve_kraken_service_and_model() {
                let is_rtl = std::env::var("ARKIB_KRAKEN_JAWI_MODEL").is_ok()
                    || std::env::var("ARKIB_KRAKEN_RUMI_MODEL").is_err();
                if let Some(kresp) = call_kraken_htr_service(
                    url.trim(),
                    &branch_a_path,
                    &branch_b_path,
                    &checkpoint,
                    is_rtl,
                    target_strip_h,
                )
                .await
                {
                    engine_used = "ImageMagick Grayscale + Kraken blla & CRNN (.mlmodel)";
                    alto_xml = kresp.alto_xml;

                    // Avoid Ollama RAM swap-thrashing on 16GB CPU hosts when Kraken already succeeded:
                    // only run per-line VLM fallback if explicitly opted in via ARKIB_ENABLE_PER_LINE_VLM_FALLBACK=1.
                    let enable_per_line_vlm = std::env::var("ARKIB_ENABLE_PER_LINE_VLM_FALLBACK")
                        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"))
                        .unwrap_or(false);
                    let jawi_vlm_model = if enable_per_line_vlm {
                        resolve_jawi_vlm_model(cfg).await.unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let jawi_vlm_url = std::env::var("ARKIB_JAWI_VLM_URL").unwrap_or_default();
                    let rgb_opt = if !jawi_vlm_model.trim().is_empty() && !kresp.lines.is_empty() {
                        let p_img = branch_a_path.clone();
                        tokio::task::spawn_blocking(move || {
                            load_rgb_image(&p_img).ok().map(|d| d.to_rgb8())
                        })
                        .await
                        .ok()
                        .flatten()
                    } else {
                        None
                    };

                    // Fix 6.7: VLM fallback is SUGGESTION ONLY — NEVER auto-overwrite Kraken's `line.text`!
                    for (idx, line) in kresp.lines.iter().enumerate() {
                        let is_low = line_needs_review(track, line.confidence);
                        let mut vlm_suggestion: Option<String> = None;
                        if is_low {
                            if let Some(ref rgb) = rgb_opt
                                && let Some(seg) = segmented_lines.get(idx)
                            {
                                let strip =
                                    dewarp_and_normalize_line_strip(rgb, seg, target_strip_h);
                                if let Ok(jpg) = encode_jpeg(&DynamicImage::ImageRgb8(strip), 90) {
                                    let b64 =
                                        base64::engine::general_purpose::STANDARD.encode(&jpg);
                                    if let Some(vlm_line) = call_dedicated_jawi_vlm_b64(
                                        cfg,
                                        &b64,
                                        jawi_vlm_url.trim(),
                                        jawi_vlm_model.trim(),
                                        true,
                                    )
                                    .await
                                    {
                                        vlm_suggestion = Some(vlm_line);
                                        stage5_vlm_suggestions += 1;
                                    }
                                }
                            }
                            low_confidence_lines.push(json!({
                                "line_index": idx,
                                "confidence": (line.confidence * 1000.0).round() / 1000.0,
                                "jawi_original": line.text,
                                "polygon": line.polygon,
                                "vlm_suggestion": vlm_suggestion,
                                "vlm_suggestion_status": if vlm_suggestion.is_some() { "pending_human_review" } else { "none" },
                                "needs_review": true,
                            }));
                        }
                        alto_line_coordinates.push(json!({
                            "line_index": idx,
                            "text": line.text,
                            "confidence": (line.confidence * 1000.0).round() / 1000.0,
                            "polygon": line.polygon,
                            "vlm_suggestion": vlm_suggestion,
                            "needs_review": is_low,
                        }));
                    }

                    if !kresp.lines.is_empty() {
                        raw_text = Some(
                            kresp
                                .lines
                                .iter()
                                .map(|l| l.text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                    } else {
                        raw_text = Some(kresp.joined_text);
                    }
                }
            } else if let Some(model) = resolve_jawi_vlm_model(cfg).await {
                let url = std::env::var("ARKIB_JAWI_VLM_URL").unwrap_or_default();
                if let Some(txt) =
                    call_dedicated_jawi_vlm(cfg, &branch_a_path, url.trim(), model.trim()).await
                {
                    engine_used = "ImageMagick + Jawi-OCR-Qwen-v2 (Suggestion Mode)";
                    raw_text = Some(txt);
                }
            }
        }
    }

    if branch_a_path != image_path
        && branch_a_path != pdf_resolved_path
        && branch_a_path != htr_masked_input
    {
        let _ = std::fs::remove_file(&branch_a_path);
    }
    if branch_b_path != image_path
        && branch_b_path != pdf_resolved_path
        && branch_b_path != htr_masked_input
        && branch_b_path != branch_a_path
    {
        let _ = std::fs::remove_file(&branch_b_path);
    }
    if htr_masked_input != image_path && htr_masked_input != pdf_resolved_path {
        let _ = std::fs::remove_file(&htr_masked_input);
    }
    if pdf_resolved_path != image_path {
        let _ = std::fs::remove_file(&pdf_resolved_path);
    }

    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let stage3_zones_json: Vec<Value> = stage3_zones
        .iter()
        .map(|z| {
            json!({
                "type": z.zone_type,
                "bbox": z.bbox,
                "confidence": (z.confidence * 1000.0).round() / 1000.0,
                "detector": z.detector,
            })
        })
        .collect();

    if let Some(extracted) = raw_text {
        // Stage 7: Separate jawi_original (untouched) + jawi_normalized (search-only) + single-candidate FST guard
        let post = post_correct_jawi_ocr_guarded(&extracted, 0.85, false);
        let norm_jawi = post["jawi_normalized"]
            .as_str()
            .unwrap_or(&extracted)
            .to_string();
        let decoded = decode_jawi_text(norm_jawi.clone()).ok();
        let rumi_text = decoded
            .as_ref()
            .and_then(|v| v["standard_malay_rumi_text"].as_str())
            .unwrap_or("")
            .to_string();
        let colophon_dates = extract_hijri_colophon_dates(&norm_jawi);

        // Stage 8: Per-zone JSON archive with jawi_original, jawi_normalized, Track B shape-only downgrade,
        // split confidence gates & overlap_review
        let stage8_records = build_stage8_archive_records(
            track,
            &stage3_zones,
            &alto_line_coordinates,
            &extracted,
            &rumi_text,
            overlap_review,
        );
        let (archive_json_path, searchable_pdf_path, searchable_pdf_status) =
            persist_stage8_archive_outputs(cfg, image_path, &stage8_records).await;

        json!({
            "mode": "specialized_engine_completed",
            "mandatory_toolchain": track.mandatory_toolchain(),
            "pymupdf_status": pymupdf_status,
            "imagemagick_status": imagemagick_status,
            "engine_used": engine_used,
            "elapsed_ms": elapsed_ms,
            "stage3_detected_zones": {
                "page": 1,
                "seal_masked_for_htr": seal_masked_in_stage3,
                "overlap_review": overlap_review,
                "zones": stage3_zones_json,
            },
            "confidence_gates": {
                "kraken_htr": 0.75,
                "paddleocr_rumi": 0.85,
                "paddleocr_ar_shape_only": "always_review"
            },
            "low_confidence_lines_count": low_confidence_lines.len(),
            "low_confidence_lines": low_confidence_lines,
            "stage5_vlm_suggestions_count": stage5_vlm_suggestions,
            "alto_xml_retained": alto_xml.is_some(),
            "alto_xml": alto_xml,
            "alto_line_coordinates": alto_line_coordinates,
            "raw_ocr_text": extracted,
            "stage6_post_correction": post,
            "stage6_colophon_hijri_dates": colophon_dates,
            "jawi_decode": decoded,
            "stage8_archive_records": stage8_records,
            "stage8_archive_json_path": archive_json_path,
            "stage8_searchable_pdf_path": searchable_pdf_path,
            "stage8_searchable_pdf_status": searchable_pdf_status,
        })
    } else {
        json!({
            "mode": "chat_vlm_chunk_fallback",
            "mandatory_toolchain": track.mandatory_toolchain(),
            "pymupdf_status": pymupdf_status,
            "imagemagick_status": imagemagick_status,
            "engine_used": engine_used,
            "elapsed_ms": elapsed_ms,
            "stage3_detected_zones": {
                "page": 1,
                "seal_masked_for_htr": seal_masked_in_stage3,
                "overlap_review": overlap_review,
                "zones": stage3_zones_json,
            },
            "confidence_gates": {
                "kraken_htr": 0.75,
                "paddleocr_rumi": 0.85,
                "paddleocr_ar_shape_only": "always_review"
            },
            "dewarped_strip_target_height_px": target_strip_h,
            "line_strip_pad_y_px": track.line_strip_pad_y(),
            "note": format!(
                "Strict required stack for {}: {:?}. Set ARKIB_PYMUPDF_URL / ARKIB_IMAGEMAGICK_BIN / ARKIB_PADDLEOCR_URL (OCR) or ARKIB_KRAKEN_URL + ARKIB_KRAKEN_JAWI_MODEL (HTR) and optional models/doclayout_yolo.onnx on the production server. Local titik-safe strips are ready below for VLM fallback.",
                track.display_label(),
                track.mandatory_toolchain()
            ),
        })
    }
}

// ─── Stage 3: DocLayout-YOLO ONNX Zone Detector (Ryzen CPU Friendly) ─────────

#[derive(Debug, Clone)]
pub struct DetectedZone {
    pub zone_type: &'static str,
    pub bbox: [u32; 4], // [x1, y1, x2, y2]
    pub confidence: f64,
    pub detector: &'static str,
}

fn find_doclayout_yolo_onnx(cfg: &AppConfig) -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("DOCLAYOUT_YOLO_ONNX_PATH") {
        let p = PathBuf::from(env_p.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let models_dir = cfg.project_root.join("models");
    for name in [
        "doclayout_yolo.onnx",
        "doclayout_yolo_docstructbench.onnx",
        "yolov8n_doclayout.onnx",
    ] {
        let p = models_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn map_doclayout_class(cls_id: usize, is_jawi_track: bool) -> &'static str {
    match cls_id {
        0 => {
            if is_jawi_track {
                "main_jawi"
            } else {
                "main_text"
            }
        }
        1 => {
            if is_jawi_track {
                "main_jawi"
            } else {
                "main_text"
            }
        }
        2 => "marginalia",
        3 => "seal",
        4 => "rubrication",
        5 => "table",
        6 => "damage",
        _ => {
            if is_jawi_track {
                "main_jawi"
            } else {
                "main_text"
            }
        }
    }
}

fn bbox_iou(a: [u32; 4], b: [u32; 4]) -> f64 {
    let ix1 = a[0].max(b[0]);
    let iy1 = a[1].max(b[1]);
    let ix2 = a[2].min(b[2]);
    let iy2 = a[3].min(b[3]);
    if ix2 <= ix1 || iy2 <= iy1 {
        return 0.0;
    }
    let inter = f64::from(ix2 - ix1) * f64::from(iy2 - iy1);
    let area_a = f64::from(a[2].saturating_sub(a[0])) * f64::from(a[3].saturating_sub(a[1]));
    let area_b = f64::from(b[2].saturating_sub(b[0])) * f64::from(b[3].saturating_sub(b[1]));
    inter / (area_a + area_b - inter).max(1.0)
}

/// Layout-first document dominance detector for `smart_image_triage`.
/// Runs `DocLayout-YOLO` ONNX when available (falling back to a fast horizontal text-band
/// periodicity estimator if `doclayout_yolo.onnx` is not installed) *before* any Laplacian
/// blur check so soft archival newsprint is never misrouted to Photo Restoration.
///
/// Returns `(is_document_dominant, text_zone_count, text_area_ratio, detector_label)`.
/// When `DocLayout-YOLO` detects sparse scene-text zones (e.g., an outdoor signboard or banner
/// occupying `< 40%` of a wide photo), crop the image to the padded union bounding box of the
/// detected text zones so background trees/people are not treated as newspaper columns and
/// CPU VLM latency is reduced. Returns `Some(cropped_png_path)` only when a meaningful crop
/// (`union_area < 0.85 * img_area`) is produced.
pub fn crop_sparse_doclayout_text_union(
    cfg: &AppConfig,
    image_path: &Path,
) -> Option<String> {
    let orig = image::open(image_path).ok()?;
    let (w, h) = orig.dimensions();
    let img_area = (f64::from(w) * f64::from(h)).max(1.0);
    let model_path = find_doclayout_yolo_onnx(cfg)?;
    let zones = run_doclayout_yolo_onnx(cfg, &model_path, &orig, false).ok()?;
    if zones.is_empty() {
        return None;
    }

    let mut text_zones = 0usize;
    let mut text_area = 0.0f64;
    let mut min_x0 = w;
    let mut min_y0 = h;
    let mut max_x1 = 0u32;
    let mut max_y1 = 0u32;

    for z in &zones {
        let is_text_zone = !matches!(z.zone_type, "figure" | "photo" | "seal" | "image");
        if is_text_zone {
            text_zones += 1;
            let x0 = z.bbox[0].min(w);
            let y0 = z.bbox[1].min(h);
            let x1 = z.bbox[2].min(w);
            let y1 = z.bbox[3].min(h);
            let zw = f64::from(x1.saturating_sub(x0));
            let zh = f64::from(y1.saturating_sub(y0));
            text_area += zw * zh;
            if x0 < min_x0 {
                min_x0 = x0;
            }
            if y0 < min_y0 {
                min_y0 = y0;
            }
            if x1 > max_x1 {
                max_x1 = x1;
            }
            if y1 > max_y1 {
                max_y1 = y1;
            }
        }
    }

    let ratio = (text_area / img_area).clamp(0.0, 1.0);
    if text_zones == 0 || ratio >= 0.40 || max_x1 <= min_x0 || max_y1 <= min_y0 {
        return None;
    }

    let pad_x = ((f64::from(w) * 0.04).round() as u32).max(16);
    let pad_y = ((f64::from(h) * 0.04).round() as u32).max(16);
    let cx0 = min_x0.saturating_sub(pad_x);
    let cy0 = min_y0.saturating_sub(pad_y);
    let cx1 = (max_x1 + pad_x).min(w);
    let cy1 = (max_y1 + pad_y).min(h);
    let cw = cx1.saturating_sub(cx0).max(1);
    let ch = cy1.saturating_sub(cy0).max(1);

    // Only crop if the padded union meaningfully trims the background (< 85% of full frame)
    if (f64::from(cw) * f64::from(ch)) / img_area >= 0.85 {
        return None;
    }

    let cropped = orig.crop_imm(cx0, cy0, cw, ch);
    let dir = cfg.project_root.join("data").join("temp_chat_uploads");
    let _ = std::fs::create_dir_all(&dir);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let out_path = dir.join(format!("jawi_text_union_{ts}.png"));
    cropped.save(&out_path).ok()?;
    Some(out_path.to_string_lossy().to_string())
}

pub fn detect_document_layout_ratio(
    cfg: &AppConfig,
    image_path: &Path,
) -> (bool, usize, f64, &'static str) {
    let Ok(orig) = image::open(image_path) else {
        return (false, 0, 0.0, "open_failed");
    };
    let (w, h) = orig.dimensions();
    let img_area = (f64::from(w) * f64::from(h)).max(1.0);

    // 1. Prefer DocLayout-YOLO ONNX if present
    if let Some(model_path) = find_doclayout_yolo_onnx(cfg)
        && let Ok(zones) = run_doclayout_yolo_onnx(cfg, &model_path, &orig, false)
        && !zones.is_empty()
    {
        let mut text_zones = 0usize;
        let mut text_area = 0.0f64;
        let mut max_conf = 0.0f64;
        for z in &zones {
            // Exclude non-body / UI-overlay / abandon classes (DocLayout-YOLO cls 2 = abandon -> "marginalia")
            let is_text_zone = matches!(
                z.zone_type,
                "main_text" | "main_jawi" | "table" | "rubrication" | "title" | "plain_text"
            );
            if !is_text_zone || z.confidence < 0.35 {
                continue;
            }
            let zw = f64::from(z.bbox[2].saturating_sub(z.bbox[0]));
            let zh = f64::from(z.bbox[3].saturating_sub(z.bbox[1]));
            let box_ratio = (zw * zh) / img_area;
            let cx = (f64::from(z.bbox[0]) + f64::from(z.bbox[2])) * 0.5 / f64::from(w.max(1));
            let cy = (f64::from(z.bbox[1]) + f64::from(z.bbox[3])) * 0.5 / f64::from(h.max(1));
            let in_corner = (cx < 0.22 || cx > 0.78) && (cy < 0.20 || cy > 0.80);
            // Ignore tiny isolated corner UI overlays (timestamps like "0:07", mute icons, watermarks)
            if box_ratio < 0.012 || (in_corner && box_ratio < 0.025) {
                continue;
            }
            text_zones += 1;
            text_area += zw * zh;
            if z.confidence > max_conf {
                max_conf = z.confidence;
            }
        }
        let ratio = (text_area / img_area).clamp(0.0, 1.0);
        // Require dominant text coverage rather than tiny isolated overlays
        let is_doc = (text_zones >= 2 && ratio >= 0.045) || (text_zones >= 1 && ratio >= 0.14);
        eprintln!(
            "[ArkibVision][layout] engine=DocLayout-YOLO ONNX raw_boxes={} kept_text_zones={} area_ratio={:.3} max_conf={:.2} is_doc={}",
            zones.len(),
            text_zones,
            ratio,
            max_conf,
            is_doc
        );
        return (is_doc, text_zones, ratio, "DocLayout-YOLO ONNX");
    }

    // 2. Deterministic horizontal text-band fallback (~2ms, works even on soft yellowed newsprint)
    let small_w = w.min(400).max(32);
    let small_h = ((f64::from(h) * f64::from(small_w) / f64::from(w.max(1))).round() as u32).max(32);
    let gray = orig
        .resize_exact(small_w, small_h, imageops::FilterType::Triangle)
        .to_luma8();
    let mut vals: Vec<u8> = gray.as_raw().to_vec();
    vals.sort_unstable();
    let n = vals.len().max(1);
    let p15 = f32::from(vals[(n * 15) / 100]);
    let p85 = f32::from(vals[((n * 85) / 100).min(n - 1)]);
    // Need clear ink-vs-paper contrast span
    if (p85 - p15) < 35.0 {
        return (false, 0, 0.0, "text_band_heuristic");
    }
    let median = f32::from(vals[n / 2]);
    let is_dark_bg = median < 120.0;
    let thresh = if is_dark_bg {
        p85 - (p85 - p15) * 0.35
    } else {
        p15 + (p85 - p15) * 0.42
    };

    let mut band_rows = 0u32;
    let mut bands = 0usize;
    let mut in_band = false;
    let mut band_start = 0u32;
    for y in 0..small_h {
        let mut ink = 0u32;
        let mut transitions = 0u32;
        let mut prev_ink = false;
        for x in 0..small_w {
            let px = f32::from(gray.get_pixel(x, y)[0]);
            let cur = if is_dark_bg { px > thresh } else { px < thresh };
            if cur {
                ink += 1;
            }
            if cur != prev_ink {
                transitions += 1;
                prev_ink = cur;
            }
        }
        let ink_ratio = f64::from(ink) / f64::from(small_w);
        // Text lines have moderate ink density (2%..65%) AND high horizontal stroke transitions (>= 10)
        let is_text_row = (0.02..=0.65).contains(&ink_ratio) && transitions >= 10;
        if is_text_row {
            band_rows += 1;
            if !in_band {
                in_band = true;
                band_start = y;
            }
        } else if in_band {
            in_band = false;
            let bh = y.saturating_sub(band_start);
            if (3..=64).contains(&bh) {
                bands += 1;
            }
        }
    }
    if in_band {
        let bh = small_h.saturating_sub(band_start);
        if (3..=64).contains(&bh) {
            bands += 1;
        }
    }
    let ratio = (f64::from(band_rows) / f64::from(small_h)).clamp(0.0, 1.0);
    let is_doc = bands >= 3 && ratio >= 0.14;
    (is_doc, bands, ratio, "text_band_heuristic")
}

/// Runs DocLayout-YOLO / YOLOv8n ONNX (`640x640` or `1024x1024`) on CPU via ONNX Runtime (`ort`).
fn run_doclayout_yolo_onnx(
    cfg: &AppConfig,
    model_path: &Path,
    orig: &DynamicImage,
    is_jawi_track: bool,
) -> Result<Vec<DetectedZone>, String> {
    let env = crate::biometrics::shared_ort_env(&cfg.ort_dylib_path)?;
    let mut sess = crate::biometrics::build_hardened_ort_session(&env, model_path, "ORT DocLayout-YOLO")?;

    let in_name = sess
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "images".to_string());
    let model_fname = model_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let default_side = if model_fname.contains("doclayout") { 1024usize } else { 640usize };
    let side: usize = std::env::var("DOCLAYOUT_YOLO_IMG_SIZE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default_side)
        .clamp(320, 1280);

    let (orig_w, orig_h) = orig.dimensions();
    let resized = orig.resize_exact(side as u32, side as u32, imageops::FilterType::Triangle);
    let rgb = resized.to_rgb8();
    let plane = side * side;
    let mut data = vec![0.0f32; 3 * plane];
    for y in 0..side {
        for x in 0..side {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            let idx = y * side + x;
            data[idx] = f32::from(p[0]) / 255.0;
            data[plane + idx] = f32::from(p[1]) / 255.0;
            data[2 * plane + idx] = f32::from(p[2]) / 255.0;
        }
    }

    let tensor = Tensor::from_array(([1usize, 3, side, side], data))
        .map_err(|e| format!("YOLO tensor error: {e}"))?;
    let outputs = sess
        .run(ort::inputs![in_name.as_str() => tensor])
        .map_err(|e| format!("YOLO run error: {e}"))?;
    let (shape, out) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("YOLO extract error: {e}"))?;

    let sx = f64::from(orig_w) / (side as f64);
    let sy = f64::from(orig_h) / (side as f64);
    let mut cands: Vec<DetectedZone> = Vec::new();

    if shape.len() == 3 && shape[2] == 6 {
        // NMS-fused DocLayout-YOLO format: [1, N, 6] => [x1, y1, x2, y2, conf, cls]
        let n = shape[1] as usize;
        for i in 0..n {
            let base = i * 6;
            let conf = f64::from(out[base + 4]);
            if conf < 0.30 {
                continue;
            }
            let x1 = (f64::from(out[base]) * sx).clamp(0.0, f64::from(orig_w - 1)) as u32;
            let y1 = (f64::from(out[base + 1]) * sy).clamp(0.0, f64::from(orig_h - 1)) as u32;
            let x2 = (f64::from(out[base + 2]) * sx).clamp(f64::from(x1 + 1), f64::from(orig_w)) as u32;
            let y2 = (f64::from(out[base + 3]) * sy).clamp(f64::from(y1 + 1), f64::from(orig_h)) as u32;
            let cls = out[base + 5].round().max(0.0) as usize;
            cands.push(DetectedZone {
                zone_type: map_doclayout_class(cls, is_jawi_track),
                bbox: [x1, y1, x2, y2],
                confidence: conf,
                detector: "DocLayout-YOLO ONNX",
            });
        }
    } else if shape.len() == 3 && shape[1] >= 5 {
        // Raw YOLOv8 format: [1, 4+C, N]
        let dims = shape[1] as usize;
        let n = shape[2] as usize;
        let num_cls = dims - 4;
        for i in 0..n {
            let mut best_c = 0usize;
            let mut best_s = 0.0f32;
            for c in 0..num_cls {
                let s = out[(4 + c) * n + i];
                if s > best_s {
                    best_s = s;
                    best_c = c;
                }
            }
            if best_s < 0.30 {
                continue;
            }
            let cx = f64::from(out[i]);
            let cy = f64::from(out[n + i]);
            let bw = f64::from(out[2 * n + i]);
            let bh = f64::from(out[3 * n + i]);
            let x1 = ((cx - bw * 0.5) * sx).clamp(0.0, f64::from(orig_w - 1)) as u32;
            let y1 = ((cy - bh * 0.5) * sy).clamp(0.0, f64::from(orig_h - 1)) as u32;
            let x2 = ((cx + bw * 0.5) * sx).clamp(f64::from(x1 + 1), f64::from(orig_w)) as u32;
            let y2 = ((cy + bh * 0.5) * sy).clamp(f64::from(y1 + 1), f64::from(orig_h)) as u32;
            cands.push(DetectedZone {
                zone_type: map_doclayout_class(best_c, is_jawi_track),
                bbox: [x1, y1, x2, y2],
                confidence: f64::from(best_s),
                detector: "YOLOv8n-DocLayout ONNX",
            });
        }
    }

    // Greedy NMS (IoU = 0.45) + Fix 5.4: 10 px padding (8-12 px range) on all YOLO boxes before cropping
    cands.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<DetectedZone> = Vec::new();
    for mut cand in cands {
        if kept.iter().all(|k| bbox_iou(k.bbox, cand.bbox) < 0.45) {
            cand.bbox = pad_zone_bbox(cand.bbox, 10, orig_w, orig_h);
            kept.push(cand);
        }
    }
    Ok(kept)
}

// ─── General Object / Vehicle-Plate / Form-Field YOLOv8n ONNX Detector ───────

#[derive(Debug, Clone)]
pub struct DetectedObject {
    pub label: String,
    #[allow(dead_code)]
    pub class_id: usize,
    pub bbox: [u32; 4], // [x1, y1, x2, y2]
    pub confidence: f64,
    pub detector: &'static str,
}

const COCO80_LABELS: &[&str] = &[
    "person", "bicycle", "car", "motorcycle", "airplane", "bus", "train", "truck", "boat",
    "traffic light", "fire hydrant", "stop sign", "parking meter", "bench", "bird", "cat", "dog",
    "horse", "sheep", "cow", "elephant", "bear", "zebra", "giraffe", "backpack", "umbrella",
    "handbag", "tie", "suitcase", "frisbee", "skis", "snowboard", "sports ball", "kite",
    "baseball bat", "baseball glove", "skateboard", "surfboard", "tennis racket", "bottle",
    "wine glass", "cup", "fork", "knife", "spoon", "bowl", "banana", "apple", "sandwich",
    "orange", "broccoli", "carrot", "hot dog", "pizza", "donut", "cake", "chair", "couch",
    "potted plant", "bed", "dining table", "toilet", "tv", "laptop", "mouse", "remote",
    "keyboard", "cell phone", "microwave", "oven", "toaster", "sink", "refrigerator", "book",
    "clock", "vase", "scissors", "teddy bear", "hair drier", "toothbrush",
];

pub fn find_yolov8n_onnx(cfg: &AppConfig) -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("YOLOV8N_ONNX_PATH") {
        let p = PathBuf::from(env_p.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let models_dir = cfg.project_root.join("models");
    for name in ["yolov8n.onnx", "yolov8n_objects.onnx", "yolov8n_plate.onnx"] {
        let p = models_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Runs general object / vehicle / signage / document YOLOv8n ONNX (640x640) on CPU via ONNX Runtime (`ort`).
pub fn detect_objects_yolov8n(
    cfg: &AppConfig,
    orig: &DynamicImage,
) -> Result<Vec<DetectedObject>, String> {
    let Some(model_path) = find_yolov8n_onnx(cfg) else {
        return Ok(Vec::new());
    };
    let env = crate::biometrics::shared_ort_env(&cfg.ort_dylib_path)?;
    let mut sess = crate::biometrics::build_hardened_ort_session(&env, &model_path, "ORT YOLOv8n")?;

    let in_name = sess
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "images".to_string());
    let side = 640usize;
    let (orig_w, orig_h) = orig.dimensions();
    let resized = orig.resize_exact(side as u32, side as u32, imageops::FilterType::Triangle);
    let rgb = resized.to_rgb8();
    let plane = side * side;
    let mut data = vec![0.0f32; 3 * plane];
    for y in 0..side {
        for x in 0..side {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            let idx = y * side + x;
            data[idx] = f32::from(p[0]) / 255.0;
            data[plane + idx] = f32::from(p[1]) / 255.0;
            data[2 * plane + idx] = f32::from(p[2]) / 255.0;
        }
    }

    let tensor = Tensor::from_array(([1usize, 3, side, side], data))
        .map_err(|e| format!("YOLOv8n tensor error: {e}"))?;
    let outputs = sess
        .run(ort::inputs![in_name.as_str() => tensor])
        .map_err(|e| format!("YOLOv8n run error: {e}"))?;
    let (shape, out) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("YOLOv8n extract error: {e}"))?;

    let sx = f64::from(orig_w) / (side as f64);
    let sy = f64::from(orig_h) / (side as f64);
    let mut cands: Vec<DetectedObject> = Vec::new();

    if shape.len() == 3 && shape[1] >= 5 {
        let dims = shape[1] as usize;
        let n = shape[2] as usize;
        let num_cls = dims - 4;
        for i in 0..n {
            let mut best_c = 0usize;
            let mut best_s = 0.0f32;
            for c in 0..num_cls {
                let s = out[(4 + c) * n + i];
                if s > best_s {
                    best_s = s;
                    best_c = c;
                }
            }
            if best_s < 0.30 {
                continue;
            }
            let cx = f64::from(out[i]);
            let cy = f64::from(out[n + i]);
            let bw = f64::from(out[2 * n + i]);
            let bh = f64::from(out[3 * n + i]);
            let x1 = ((cx - bw * 0.5) * sx).clamp(0.0, f64::from(orig_w.saturating_sub(1))) as u32;
            let y1 = ((cy - bh * 0.5) * sy).clamp(0.0, f64::from(orig_h.saturating_sub(1))) as u32;
            let x2 = ((cx + bw * 0.5) * sx).clamp(f64::from(x1 + 1), f64::from(orig_w)) as u32;
            let y2 = ((cy + bh * 0.5) * sy).clamp(f64::from(y1 + 1), f64::from(orig_h)) as u32;
            let label = COCO80_LABELS
                .get(best_c)
                .copied()
                .unwrap_or("object")
                .to_string();
            cands.push(DetectedObject {
                label,
                class_id: best_c,
                bbox: [x1, y1, x2, y2],
                confidence: (f64::from(best_s) * 1000.0).round() / 1000.0,
                detector: "YOLOv8n ONNX",
            });
        }
    }

    cands.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<DetectedObject> = Vec::new();
    for mut cand in cands {
        if kept.iter().all(|k| bbox_iou(k.bbox, cand.bbox) < 0.45) {
            cand.bbox = pad_zone_bbox(cand.bbox, 10, orig_w, orig_h);
            kept.push(cand);
        }
    }
    Ok(kept)
}

/// Derives a candidate license-plate / lower-front bumper ROI from a detected vehicle box (`car`/`motorcycle`/`bus`/`truck`).
#[allow(dead_code)]
pub fn derive_vehicle_plate_roi(vehicle_bbox: [u32; 4]) -> [u32; 4] {
    let [x1, y1, x2, y2] = vehicle_bbox;
    let w = x2.saturating_sub(x1);
    let h = y2.saturating_sub(y1);
    let px1 = x1 + (w * 15 / 100);
    let px2 = x2.saturating_sub(w * 15 / 100).max(px1 + 1);
    let py1 = y1 + (h * 52 / 100);
    let py2 = y2.saturating_sub(h * 5 / 100).max(py1 + 1);
    [px1, py1, px2, py2]
}

/// Stage 3 Zone Detector: runs DocLayout-YOLO ONNX if dropped in `models/`, otherwise builds
/// clean archival zones (`main_jawi`/`main_text`, `marginalia`, `colophon`) from segmented lines.
pub fn detect_page_zones(
    cfg: &AppConfig,
    image_path: &Path,
    track: OcrTrack,
    segmented_lines: &[SegmentedLine],
) -> Vec<DetectedZone> {
    let is_jawi = track != OcrTrack::TrackAPrintedRumi;
    if let Some(yolo_path) = find_doclayout_yolo_onnx(cfg)
        && let Ok(img) = load_rgb_image(image_path)
        && let Ok(zones) = run_doclayout_yolo_onnx(cfg, &yolo_path, &img, is_jawi)
        && !zones.is_empty()
    {
        return zones;
    }

    // Deterministic zone grouping fallback from Stage 2 segmented lines
    let mut zones: Vec<DetectedZone> = Vec::new();
    for &rtype in &["matan", "colophon", "marginalia"] {
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut count = 0usize;
        for l in segmented_lines.iter().filter(|l| l.region_type == rtype) {
            min_x = min_x.min(l.x0 as u32);
            min_y = min_y.min(l.y0 as u32);
            max_x = max_x.max(l.x1 as u32);
            max_y = max_y.max(l.y1 as u32);
            count += 1;
        }
        if count > 0 && max_x > min_x && max_y > min_y {
            let ztype = match rtype {
                "matan" => {
                    if is_jawi {
                        "main_jawi"
                    } else {
                        "main_text"
                    }
                }
                "colophon" => "colophon",
                _ => "marginalia",
            };
            zones.push(DetectedZone {
                zone_type: ztype,
                bbox: [min_x, min_y, max_x, max_y],
                confidence: 0.85,
                detector: "Native Layout Zone Fallback (drop models/doclayout_yolo.onnx for YOLO)",
            });
        }
    }
    zones
}

/// Fix 5: Pads YOLO zone boxes by 10 px (8-12 px safe range) so Jawi letters/titik aren't sliced.
pub fn pad_zone_bbox(bbox: [u32; 4], pad_px: u32, img_w: u32, img_h: u32) -> [u32; 4] {
    [
        bbox[0].saturating_sub(pad_px),
        bbox[1].saturating_sub(pad_px),
        (bbox[2] + pad_px).min(img_w.saturating_sub(1)),
        (bbox[3] + pad_px).min(img_h.saturating_sub(1)),
    ]
}

/// Fraction of zone `a` covered by intersection with zone `b`.
pub fn zone_overlap_fraction(a: [u32; 4], b: [u32; 4]) -> f64 {
    let ix1 = a[0].max(b[0]);
    let iy1 = a[1].max(b[1]);
    let ix2 = a[2].min(b[2]);
    let iy2 = a[3].min(b[3]);
    if ix2 <= ix1 || iy2 <= iy1 {
        return 0.0;
    }
    let inter = f64::from(ix2 - ix1) * f64::from(iy2 - iy1);
    let area_a = f64::from(a[2].saturating_sub(a[0])) * f64::from(a[3].saturating_sub(a[1]));
    inter / area_a.max(1.0)
}

/// Fix 5: Stage-3 Seal/Rubrication Masking & Marginalia Overlap Guard:
/// - If a `seal` or `rubrication` zone overlaps `main_jawi` > 10%, creates an HTR-only copy
///   with the overlapping seal/rubrication area whited-out (keeping original visual copy untouched!).
/// - If `marginalia` overlaps `main_jawi` > 30%, flags `overlap_review = true` (no hard-crop).
pub fn prepare_stage3_seal_mask_and_overlap_guard(
    image_path: &Path,
    zones: &[DetectedZone],
) -> (PathBuf, bool, bool) {
    let main_zones: Vec<[u32; 4]> = zones
        .iter()
        .filter(|z| matches!(z.zone_type, "main_jawi" | "main_text"))
        .map(|z| z.bbox)
        .collect();
    if main_zones.is_empty() {
        return (image_path.to_path_buf(), false, false);
    }

    let mut seals_to_mask: Vec<[u32; 4]> = Vec::new();
    let mut overlap_review = false;

    for z in zones {
        if matches!(z.zone_type, "seal" | "rubrication")
            && main_zones
                .iter()
                .any(|&mb| zone_overlap_fraction(z.bbox, mb) > 0.10)
        {
            seals_to_mask.push(z.bbox);
        }
        if z.zone_type == "marginalia"
            && main_zones
                .iter()
                .any(|&mb| zone_overlap_fraction(z.bbox, mb) > 0.30)
        {
            overlap_review = true;
        }
    }

    if seals_to_mask.is_empty() {
        return (image_path.to_path_buf(), false, overlap_review);
    }

    if let Ok(img) = load_rgb_image(image_path) {
        let mut htr_rgb = img.to_rgb8();
        let (w, h) = htr_rgb.dimensions();
        // Estimate paper background color from top-left margin
        let paper_bg = *htr_rgb.get_pixel(2.min(w - 1), 2.min(h - 1));
        for bbox in seals_to_mask {
            let pbox = pad_zone_bbox(bbox, 4, w, h);
            for y in pbox[1]..=pbox[3].min(h - 1) {
                for x in pbox[0]..=pbox[2].min(w - 1) {
                    htr_rgb.put_pixel(x, y, paper_bg);
                }
            }
        }
        let masked_path = std::env::temp_dir()
            .join(format!("arkib_stage3_htr_masked_{}.png", std::process::id()));
        if htr_rgb.save(&masked_path).is_ok() {
            return (masked_path, true, overlap_review);
        }
    }

    (image_path.to_path_buf(), false, overlap_review)
}

// ─── Stage 8: Per-Zone JSON Archive & PyMuPDF Searchable PDF Builder ─────────

/// Builds the Stage 8 structured archival JSON records per page, per zone, per line:
/// - Fix 2: Track B (`printed_jawi_shape_only`) sets `engine: "paddleocr-ar-shape-only"`,
///   `confidence: 0.0`, `needs_review: true`, `jawi: null`, `jawi_original: null`, `jawi_normalized: null`.
/// - Fix 3 & 4: Stores `jawi_original` (untouched HTR) + `jawi_normalized` (search-only) separately,
///   with `fst_repaired`, `fst_candidates_count`, and `ambiguous_candidates`.
/// - Fix 6.3 & 6.7: Split confidence gates (Kraken < 0.75, PaddleOCR Rumi < 0.85) + VLM suggestions only.
pub fn build_stage8_archive_records(
    track: OcrTrack,
    zones: &[DetectedZone],
    alto_lines: &[Value],
    raw_text: &str,
    rumi_text: &str,
    overlap_review: bool,
) -> Vec<Value> {
    let is_kraken = track == OcrTrack::TrackCHandwrittenManuscript;
    let is_track_b = track == OcrTrack::TrackBPrintedJawiShapeOnly;
    let engine = if is_kraken {
        "kraken"
    } else if is_track_b {
        "paddleocr-ar-shape-only"
    } else {
        "paddleocr"
    };
    let primary_zone = zones
        .first()
        .map(|z| z.zone_type)
        .unwrap_or(if is_kraken {
            "main_jawi"
        } else if is_track_b {
            "printed_jawi_shape_only"
        } else {
            "main_text"
        });
    let primary_bbox = zones.first().map(|z| z.bbox).unwrap_or([0, 0, 0, 0]);
    let is_protected_zone = matches!(primary_zone, "colophon" | "seal");

    // Fix 2: Never auto-accept Track B PaddleOCR Arabic as final Jawi!
    if is_track_b {
        return vec![json!({
            "schema_version": "2.1",
            "page": 1,
            "zone": primary_zone,
            "engine": "paddleocr-ar-shape-only",
            "jawi": Value::Null,
            "jawi_original": Value::Null,
            "jawi_normalized": Value::Null,
            "shape_only_draft": raw_text,
            "rumi": Value::Null,
            "confidence": 0.0,
            "needs_review": true,
            "fst_repaired": false,
            "fst_candidates_count": 0,
            "ambiguous_candidates": [],
            "vlm_suggestion": Value::Null,
            "overlap_review": overlap_review,
            "bbox": primary_bbox,
            "note": "PaddleOCR Arabic is shape-only and cannot decode Jawi letters (چ ڠ ڤ ݢ ڽ). Routed to Kraken printed-Jawi or human review queue.",
        })];
    }

    if !alto_lines.is_empty() {
        return alto_lines
            .iter()
            .map(|l| {
                let txt = l.get("text").and_then(Value::as_str).unwrap_or("");
                let conf = l.get("confidence").and_then(Value::as_f64).unwrap_or(0.90);
                let vlm_sugg = l.get("vlm_suggestion").cloned().unwrap_or(Value::Null);
                let post = if is_kraken {
                    post_correct_jawi_ocr_guarded(txt, conf, is_protected_zone)
                } else {
                    json!({})
                };
                let jawi_norm = post["jawi_normalized"].as_str().unwrap_or(txt);
                let decoded_line = if is_kraken {
                    decode_jawi_text(jawi_norm.to_string())
                        .ok()
                        .and_then(|v| v["standard_malay_rumi_text"].as_str().map(str::to_string))
                        .unwrap_or_else(|| txt.to_string())
                } else {
                    txt.to_string()
                };
                let review = line_needs_review(track, conf)
                    || post["needs_review"].as_bool().unwrap_or(false)
                    || overlap_review;
                json!({
                    "schema_version": "2.1",
                    "page": 1,
                    "zone": primary_zone,
                    "engine": engine,
                    "jawi": if is_kraken { Value::String(txt.to_string()) } else { Value::Null },
                    "jawi_original": if is_kraken { Value::String(txt.to_string()) } else { Value::Null },
                    "jawi_normalized": if is_kraken { Value::String(jawi_norm.to_string()) } else { Value::Null },
                    "rumi": decoded_line,
                    "confidence": (conf * 1000.0).round() / 1000.0,
                    "needs_review": review,
                    "fst_repaired": post["fst_repaired"].as_bool().unwrap_or(false),
                    "fst_candidates_count": post["fst_candidates_count"].as_u64().unwrap_or(0),
                    "ambiguous_candidates": post.get("ambiguous_candidates").cloned().unwrap_or_else(|| json!([])),
                    "vlm_suggestion": vlm_sugg,
                    "overlap_review": overlap_review,
                    "bbox": primary_bbox,
                })
            })
            .collect();
    }

    let post = if is_kraken {
        post_correct_jawi_ocr_guarded(raw_text, 0.90, is_protected_zone)
    } else {
        json!({})
    };
    let jawi_norm = post["jawi_normalized"].as_str().unwrap_or(raw_text);
    let review = line_needs_review(track, 0.90)
        || post["needs_review"].as_bool().unwrap_or(false)
        || overlap_review;
    vec![json!({
        "schema_version": "2.1",
        "page": 1,
        "zone": primary_zone,
        "engine": engine,
        "jawi": if is_kraken { Value::String(raw_text.to_string()) } else { Value::Null },
        "jawi_original": if is_kraken { Value::String(raw_text.to_string()) } else { Value::Null },
        "jawi_normalized": if is_kraken { Value::String(jawi_norm.to_string()) } else { Value::Null },
        "rumi": if rumi_text.is_empty() { raw_text } else { rumi_text },
        "confidence": 0.90,
        "needs_review": review,
        "fst_repaired": post["fst_repaired"].as_bool().unwrap_or(false),
        "fst_candidates_count": post["fst_candidates_count"].as_u64().unwrap_or(0),
        "ambiguous_candidates": post.get("ambiguous_candidates").cloned().unwrap_or_else(|| json!([])),
        "vlm_suggestion": Value::Null,
        "overlap_review": overlap_review,
        "bbox": primary_bbox,
    })]
}

/// Persists Stage 8 per-zone JSON archive to `data/processed/ocr_archives/` and optionally calls
/// `ARKIB_PYMUPDF_SEARCHABLE_PDF_URL` to embed an invisible searchable text layer over the scan.
async fn persist_stage8_archive_outputs(
    cfg: &AppConfig,
    image_path: &Path,
    records: &[Value],
) -> (Option<String>, Option<String>, &'static str) {
    let out_dir = cfg.project_root.join("data").join("processed").join("ocr_archives");
    let _ = std::fs::create_dir_all(&out_dir);
    let stem = image_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archival_page");
    let short = &Uuid::new_v4().simple().to_string()[..8];

    let json_path = out_dir.join(format!("{stem}_archive_{short}.json"));
    let saved_json = serde_json::to_vec_pretty(&json!({
        "page": 1,
        "source_file": image_path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
        "records": records,
    }))
    .ok()
    .and_then(|bytes| std::fs::write(&json_path, bytes).ok())
    .map(|_| json_path.to_string_lossy().to_string());

    if let Ok(url) = std::env::var("ARKIB_PYMUPDF_SEARCHABLE_PDF_URL")
        && !url.trim().is_empty()
    {
        let p = image_path.to_path_buf();
        if let Ok(Ok(b64)) = tokio::task::spawn_blocking(move || encode_image_b64(&p, 2400)).await
            && let Ok(client) = reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(60))
                .build()
            && let Ok(resp) = client
                .post(url.trim())
                .json(&json!({ "image_base64": b64, "records": records }))
                .send()
                .await
            && resp.status().is_success()
            && let Ok(body) = resp.json::<Value>().await
            && let Some(pdf_b64) = body.get("pdf_base64").and_then(Value::as_str)
            && let Ok(pdf_bytes) = base64::engine::general_purpose::STANDARD.decode(pdf_b64)
        {
            let pdf_path = out_dir.join(format!("{stem}_searchable_{short}.pdf"));
            if std::fs::write(&pdf_path, pdf_bytes).is_ok() {
                return (
                    saved_json,
                    Some(pdf_path.to_string_lossy().to_string()),
                    "PyMuPDF Searchable PDF built (original scan + invisible text layer)",
                );
            }
        }
    }

    (
        saved_json,
        None,
        "JSON archive saved (set ARKIB_PYMUPDF_SEARCHABLE_PDF_URL for invisible-text Searchable PDF)",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn test_stage3_zones_and_stage8_archive_json() {
        let zones = vec![DetectedZone {
            zone_type: "main_jawi",
            bbox: [40, 60, 760, 1020],
            confidence: 0.94,
            detector: "DocLayout-YOLO ONNX",
        }];
        let kraken_recs = build_stage8_archive_records(
            OcrTrack::TrackCHandwrittenManuscript,
            &zones,
            &[],
            "اركيب نڬارا مليسيا",
            "Arkib Negara Malaysia",
            false,
        );
        assert_eq!(kraken_recs.len(), 1);
        assert_eq!(kraken_recs[0]["engine"], "kraken");
        assert_eq!(kraken_recs[0]["zone"], "main_jawi");
        assert_eq!(kraken_recs[0]["jawi_original"], "اركيب نڬارا مليسيا");
        assert_eq!(kraken_recs[0]["jawi_normalized"], "ارکيب نݢارا مليسيا".replace('ي', "ی"));
        assert_eq!(kraken_recs[0]["rumi"], "Arkib Negara Malaysia");

        let paddle_recs = build_stage8_archive_records(
            OcrTrack::TrackAPrintedRumi,
            &zones,
            &[],
            "",
            "ARKIB NEGARA MALAYSIA 1957",
            false,
        );
        assert_eq!(paddle_recs[0]["engine"], "paddleocr");
        assert!(paddle_recs[0]["jawi"].is_null());
        assert_eq!(paddle_recs[0]["rumi"], "ARKIB NEGARA MALAYSIA 1957");
    }

    #[test]
    fn test_track_b_paddleocr_arabic_not_auto_accepted_as_jawi() {
        // Fix 2: Track B containing چ and ڠ must NEVER be auto-accepted as final Jawi
        let zones = vec![DetectedZone {
            zone_type: "printed_jawi_shape_only",
            bbox: [20, 20, 300, 120],
            confidence: 0.88,
            detector: "DocLayout-YOLO ONNX",
        }];
        let recs = build_stage8_archive_records(
            OcrTrack::TrackBPrintedJawiShapeOnly,
            &zones,
            &[],
            "چاري ڤڠݢيل",
            "",
            false,
        );
        assert_eq!(recs[0]["engine"], "paddleocr-ar-shape-only");
        assert_eq!(recs[0]["confidence"], 0.0);
        assert_eq!(recs[0]["needs_review"], true);
        assert!(recs[0]["jawi"].is_null());
        assert!(recs[0]["jawi_original"].is_null());
        assert_eq!(recs[0]["shape_only_draft"], "چاري ڤڠݢيل");
    }

    #[test]
    fn test_stage3_seal_masking_and_marginalia_overlap_guard() {
        // Fix 5: Seal overlapping main_jawi > 10% creates a masked HTR copy; marginalia > 30% sets overlap_review
        let mut img = RgbImage::from_pixel(200, 200, Rgb([245, 240, 225]));
        // Draw dark red seal inside main_jawi area
        for y in 40..80 {
            for x in 40..80 {
                img.put_pixel(x, y, Rgb([180, 20, 20]));
            }
        }
        let tmp = std::env::temp_dir().join("arkib_test_stage3_seal.png");
        img.save(&tmp).expect("save seal test image");
        let zones = vec![
            DetectedZone {
                zone_type: "main_jawi",
                bbox: [20, 20, 180, 180],
                confidence: 0.92,
                detector: "test",
            },
            DetectedZone {
                zone_type: "seal",
                bbox: [40, 40, 80, 80],
                confidence: 0.90,
                detector: "test",
            },
            DetectedZone {
                zone_type: "marginalia",
                bbox: [10, 20, 100, 140],
                confidence: 0.85,
                detector: "test",
            },
        ];
        let (htr_path, seal_masked, overlap_review) =
            prepare_stage3_seal_mask_and_overlap_guard(&tmp, &zones);
        assert!(seal_masked, "Overlapping seal must be masked in Stage 3 HTR copy");
        assert!(overlap_review, "Marginalia overlapping main_jawi > 30% must set overlap_review");
        assert_ne!(htr_path, tmp, "HTR masked copy must be separate from original visual copy");
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&htr_path);
    }

    #[test]
    fn test_pymupdf_tofu_gate_and_split_confidence_gates() {
        // Fix 6.1: Garbled/tofu text rejected; clean text accepted
        assert!(is_garbled_or_tofu_text("hello \u{FFFD}\u{FFFD}\u{E001} world"));
        assert!(!is_garbled_or_tofu_text("Arkib Negara Malaysia 1957 Official Record"));

        // Fix 6.3: Split confidence gates
        assert!(line_needs_review(OcrTrack::TrackCHandwrittenManuscript, 0.74));
        assert!(!line_needs_review(OcrTrack::TrackCHandwrittenManuscript, 0.76));
        assert!(line_needs_review(OcrTrack::TrackAPrintedRumi, 0.84));
        assert!(!line_needs_review(OcrTrack::TrackAPrintedRumi, 0.86));
        assert!(line_needs_review(OcrTrack::TrackBPrintedJawiShapeOnly, 0.99));

        // Fix 6.4: Jawi 64px vs Rumi 48px
        assert_eq!(OcrTrack::TrackCHandwrittenManuscript.target_line_height_px(), 64);
        assert_eq!(OcrTrack::TrackCHandwrittenManuscript.line_strip_pad_y(), 12);
        assert_eq!(OcrTrack::TrackAPrintedRumi.target_line_height_px(), 48);
    }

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
        assert_eq!(res.layout_json["reading_order"], "LTR");

        // Verify manual override works
        assert_eq!(
            OcrTrack::from_override("track_c"),
            Some(OcrTrack::TrackCHandwrittenManuscript)
        );
        assert_eq!(
            OcrTrack::from_override("track_b"),
            Some(OcrTrack::TrackBPrintedJawiShapeOnly)
        );
    }

    #[test]
    fn test_line_dewarper_and_confidence_gate() {
        // Synthetic wavy manuscript line on aged cream paper
        let mut img = RgbImage::from_pixel(320, 80, Rgb([242, 232, 205]));
        let mut pts = Vec::new();
        for x in 20u32..300 {
            let wave = (f64::from(x) / 35.0).sin() * 6.0;
            let cy = (40.0 + wave).round() as u32;
            for dy in 0..3 {
                img.put_pixel(x, (cy + dy).min(79), Rgb([25, 20, 15]));
            }
            if x % 35 == 20 {
                pts.push((x, cy));
            }
        }
        let seg = SegmentedLine {
            line_index: 0,
            x0: 20,
            y0: 25,
            x1: 300,
            y1: 58,
            region_type: "matan",
            reading_order: "RTL",
            baseline_points: pts,
            baseline_waviness_px: 4.2,
        };
        let strip64 = dewarp_and_normalize_line_strip(&img, &seg, 64);
        assert_eq!(strip64.height(), 64);
        assert!(strip64.width() > 64);

        let strip48 = dewarp_and_normalize_line_strip(&img, &seg, 48);
        assert_eq!(strip48.height(), 48);

        // Stage 5 confidence gate (< 0.75 triggers fallback, >= 0.75 skips)
        assert!(should_trigger_vlm_fallback(0.62, 0.75));
        assert!(!should_trigger_vlm_fallback(0.88, 0.75));
    }

    #[test]
    fn test_doclayout_yolo_and_yolov8n_onnx_inference() {
        let roi = derive_vehicle_plate_roi([100, 100, 300, 300]);
        assert_eq!(roi, [130, 204, 270, 290]);

        let cfg = AppConfig::load();
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(320, 240, Rgb([236, 228, 210])));
        if let Some(doc_model) = find_doclayout_yolo_onnx(&cfg) {
            let zones = run_doclayout_yolo_onnx(&cfg, &doc_model, &img, true)
                .expect("DocLayout-YOLO ONNX should run cleanly on CPU");
            assert!(zones.len() < 500);
        }
        if find_yolov8n_onnx(&cfg).is_some() {
            let objs = detect_objects_yolov8n(&cfg, &img)
                .expect("YOLOv8n ONNX should run cleanly on CPU");
            assert!(objs.len() < 500);
        }
    }

    #[test]
    fn test_natural_scene_photo_never_routes_to_handwritten_manuscript() {
        // Synthetic outdoor park photo (640x360):
        // - Vibrant green grass/trees (high saturation -> triggers natural_scene_photo)
        // - Large warm beige wooden signboard in left half (triggers high aged_paper_pct + dark text)
        // - Reddish flower/collar accent (triggers rubrication heuristic)
        let mut rgb = RgbImage::new(640, 360);
        for y in 0..360 {
            for x in 0..640 {
                let px = if x < 340 && y >= 50 && y < 270 {
                    // Warm beige wooden signboard
                    Rgb([228, 208, 170])
                } else if y < 120 {
                    // Bright blue sky
                    Rgb([70, 155, 235])
                } else if x > 420 && x < 540 && y > 160 && y < 260 {
                    // Vivid red/orange accent (false rubrication trigger on non-manuscripts)
                    Rgb([210, 45, 40])
                } else {
                    // Lush green park grass/trees
                    Rgb([45, 145, 55])
                };
                rgb.put_pixel(x, y, px);
            }
        }
        // Draw 3 dark horizontal text bands inside the beige signboard
        for &band_y in &[95u32, 150, 205] {
            for y in band_y..(band_y + 14) {
                for x in 45..305 {
                    if (x / 10) % 2 == 0 {
                        rgb.put_pixel(x, y, Rgb([28, 24, 20]));
                    }
                }
            }
        }

        let dyn_img = DynamicImage::ImageRgb8(rgb);
        let tmp = std::env::temp_dir().join("arkib_test_natural_scene_signboard.png");
        dyn_img.save(&tmp).unwrap();
        let analysis = analyze_layout_and_route(&tmp, "auto").unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            analysis.layout_json["image_domain"].as_str(),
            Some("natural_scene_photo"),
            "Expected outdoor park signboard to classify as natural_scene_photo: {}",
            analysis.layout_json
        );
        assert_ne!(
            analysis.track,
            OcrTrack::TrackCHandwrittenManuscript,
            "natural_scene_photo must NEVER route to track_c_handwritten_manuscript even with beige signboard / red accents! routing={}",
            analysis.routing_json
        );
    }
}
