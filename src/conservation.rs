#![forbid(unsafe_code)]

//! Archival Image Quality Analysis, Damage Classification & Restoration Engine (Native Rust):
//! - Image Quality: Resolution, Lighting/Exposure, Readability/Sharpness
//! - Archival Damage Detection: Tear, Faded, Mold, Aging (classified as none / light / medium / heavy)
//! - Physical Conservation / Healing Recommendations (fungal removal, controlled drying, coating, Kozo mending, deacidification)
//! - Digital Image Quality Enhancement (de-yellowing, exposure correction, autocontrast, unsharp mask)

use crate::config::AppConfig;
use crate::metadata::profile_slug;
use crate::vision_ops::{encode_jpeg, load_rgb_image};
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageBuffer, Rgb, RgbImage};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageLevel {
    None,
    Light,
    Medium,
    Heavy,
}

impl DamageLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Light => "light",
            Self::Medium => "medium",
            Self::Heavy => "heavy",
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Light => 1,
            Self::Medium => 2,
            Self::Heavy => 3,
        }
    }

    fn from_score(score: f64, light: f64, medium: f64, heavy: f64) -> Self {
        if score >= heavy {
            Self::Heavy
        } else if score >= medium {
            Self::Medium
        } else if score >= light {
            Self::Light
        } else {
            Self::None
        }
    }
}

#[derive(Clone, Debug)]
struct PixelStats {
    width: u32,
    height: u32,
    mean_luma: f64,
    std_luma: f64,
    p5_luma: f64,
    p95_luma: f64,
    dark_clip_ratio: f64,
    bright_clip_ratio: f64,
    laplacian_sharpness: f64,
    faded_score: f64,
    aging_score: f64,
    mold_score: f64,
    tear_score: f64,
}

fn compute_pixel_stats(img: &DynamicImage) -> PixelStats {
    let (orig_w, orig_h) = img.dimensions();
    // Analyze on a normalized working canvas (up to 640px) for fast, consistent signal scaling.
    let work = if orig_w.max(orig_h) > 640 {
        img.thumbnail(640, 640).to_rgb8()
    } else {
        img.to_rgb8()
    };
    let (w, h) = work.dimensions();
    let total = ((w as usize) * (h as usize)).max(1);

    let mut luma = vec![0.0_f64; total];
    let mut hist = [0usize; 256];
    let mut sum_luma = 0.0_f64;
    let mut dark_clip = 0usize;
    let mut bright_clip = 0usize;
    let mut warm_pixels = 0usize;
    let mut mold_pixels = 0usize;
    let mut sum_sat = 0.0_f64;
    let mut sum_rb_diff = 0.0_f64;

    for y in 0..h {
        for x in 0..w {
            let p = work.get_pixel(x, y);
            let r = f64::from(p[0]);
            let g = f64::from(p[1]);
            let b = f64::from(p[2]);
            let y_val = 0.299 * r + 0.587 * g + 0.114 * b;
            let idx = (y as usize) * (w as usize) + (x as usize);
            luma[idx] = y_val;
            hist[(y_val.round().clamp(0.0, 255.0)) as usize] += 1;
            sum_luma += y_val;
            if y_val < 25.0 {
                dark_clip += 1;
            } else if y_val > 235.0 {
                bright_clip += 1;
            }

            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 0.0 {
                (max_c - min_c) / max_c
            } else {
                0.0
            };
            sum_sat += sat;
            sum_rb_diff += (r - b).max(0.0);

            // Aging / yellowing / foxing cast: warm yellowish-brown paper tones.
            if r > g + 8.0 && g > b + 8.0 && y_val > 85.0 && y_val < 235.0 {
                warm_pixels += 1;
            }
            // Mold / fungal spotting: dark greenish-gray or irregular olive/brown blotches.
            if (22.0..=115.0).contains(&y_val)
                && ((g >= r && g > b + 6.0) || (r > b + 12.0 && g > b + 8.0 && y_val < 95.0))
            {
                mold_pixels += 1;
            }
        }
    }

    let mean_luma = sum_luma / (total as f64);
    let var_luma: f64 = luma
        .iter()
        .map(|&v| {
            let d = v - mean_luma;
            d * d
        })
        .sum::<f64>()
        / (total as f64);
    let std_luma = var_luma.sqrt();

    let percentile = |pct: f64| -> f64 {
        let target = ((total as f64) * pct) as usize;
        let mut acc = 0usize;
        for (i, &cnt) in hist.iter().enumerate() {
            acc += cnt;
            if acc >= target {
                return i as f64;
            }
        }
        255.0
    };
    let p5_luma = percentile(0.05);
    let p95_luma = percentile(0.95);
    let dyn_range = (p95_luma - p5_luma).max(0.0);

    // Laplacian energy for sharpness / text readability + border/interior tear discontinuity.
    let mut lap_sum = 0.0_f64;
    let mut lap_sq_sum = 0.0_f64;
    let mut lap_cnt = 0usize;
    let mut border_void_edges = 0usize;
    let mut border_pixels = 0usize;
    let mut interior_void_edges = 0usize;

    let wu = w as usize;
    let hu = h as usize;
    if wu >= 4 && hu >= 4 {
        for y in 1..(hu - 1) {
            for x in 1..(wu - 1) {
                let idx = y * wu + x;
                let c = luma[idx];
                let lap =
                    (4.0 * c - luma[idx - 1] - luma[idx + 1] - luma[idx - wu] - luma[idx + wu])
                        .abs();
                lap_sum += lap;
                lap_sq_sum += lap * lap;
                lap_cnt += 1;

                let is_border = x < (wu / 10).max(2)
                    || x >= wu - (wu / 10).max(2)
                    || y < (hu / 10).max(2)
                    || y >= hu - (hu / 10).max(2);
                let is_abrupt_void = (c < 22.0 || c > 246.0)
                    && ((c - luma[idx - 1]).abs() > 85.0
                        || (c - luma[idx + 1]).abs() > 85.0
                        || (c - luma[idx - wu]).abs() > 85.0
                        || (c - luma[idx + wu]).abs() > 85.0);
                if is_border {
                    border_pixels += 1;
                    if is_abrupt_void {
                        border_void_edges += 1;
                    }
                } else if is_abrupt_void {
                    interior_void_edges += 1;
                }
            }
        }
    }
    let lap_mean = if lap_cnt > 0 {
        lap_sum / (lap_cnt as f64)
    } else {
        0.0
    };
    let lap_var = if lap_cnt > 0 {
        (lap_sq_sum / (lap_cnt as f64) - lap_mean * lap_mean).max(0.0)
    } else {
        0.0
    };
    let laplacian_sharpness = lap_var.sqrt();

    let mean_sat = sum_sat / (total as f64);
    let mean_rb = sum_rb_diff / (total as f64);
    let warm_ratio = (warm_pixels as f64) / (total as f64);
    let mold_ratio = (mold_pixels as f64) / (total as f64);
    let border_tear_ratio = if border_pixels > 0 {
        (border_void_edges as f64) / (border_pixels as f64)
    } else {
        0.0
    };
    let interior_tear_ratio = (interior_void_edges as f64) / (total as f64);

    // Normalized 0..1 damage scores calibrated for historical documents & photographs.
    let faded_score =
        (1.0 - (dyn_range / 170.0).min(1.0)) * 0.65 + (1.0 - (std_luma / 52.0).min(1.0)) * 0.35;
    let aging_score = (warm_ratio * 1.45).min(1.0) * 0.65
        + ((mean_rb / 45.0).min(1.0)) * 0.35
        + if mean_sat < 0.08 { -0.15 } else { 0.0 };
    let aging_score = aging_score.clamp(0.0, 1.0);
    let mold_score = (mold_ratio * 3.8).clamp(0.0, 1.0);
    let tear_score = ((border_tear_ratio * 14.0) + (interior_tear_ratio * 22.0)).clamp(0.0, 1.0);

    PixelStats {
        width: orig_w,
        height: orig_h,
        mean_luma,
        std_luma,
        p5_luma,
        p95_luma,
        dark_clip_ratio: (dark_clip as f64) / (total as f64),
        bright_clip_ratio: (bright_clip as f64) / (total as f64),
        laplacian_sharpness,
        faded_score: faded_score.clamp(0.0, 1.0),
        aging_score,
        mold_score,
        tear_score,
    }
}

fn quality_scores_from_stats(s: &PixelStats) -> Value {
    // Resolution score (0..100)
    let min_dim = s.width.min(s.height) as f64;
    let megapixels = (f64::from(s.width) * f64::from(s.height)) / 1_000_000.0;
    let res_score = ((min_dim / 1200.0).min(1.0) * 70.0 + (megapixels / 2.0).min(1.0) * 30.0)
        .round()
        .clamp(0.0, 100.0);
    let res_grade = if res_score >= 80.0 {
        "ARCHIVAL_HIGH"
    } else if res_score >= 55.0 {
        "GOOD"
    } else if res_score >= 30.0 {
        "FAIR"
    } else {
        "LOW_RESOLUTION"
    };

    // Lighting / Exposure score (0..100)
    let exposure_penalty = ((s.mean_luma - 135.0).abs() / 115.0).min(1.0) * 45.0;
    let clip_penalty = ((s.dark_clip_ratio + s.bright_clip_ratio) * 100.0).min(35.0);
    let contrast_bonus = (s.std_luma / 55.0).min(1.0) * 20.0;
    let light_score = (80.0 - exposure_penalty - clip_penalty + contrast_bonus)
        .round()
        .clamp(0.0, 100.0);
    let light_condition = if s.mean_luma < 65.0 {
        "UNDEREXPOSED_DARK"
    } else if s.mean_luma > 215.0 {
        "OVEREXPOSED_WASHED_OUT"
    } else if s.std_luma < 24.0 {
        "LOW_CONTRAST_FLAT"
    } else {
        "BALANCED"
    };

    // Readability / Sharpness score (0..100)
    let sharp_component = (s.laplacian_sharpness / 36.0).min(1.0) * 65.0;
    let range_component = ((s.p95_luma - s.p5_luma) / 180.0).min(1.0) * 35.0;
    let read_score = (sharp_component + range_component)
        .round()
        .clamp(0.0, 100.0);
    let read_grade = if read_score >= 75.0 {
        "HIGH_READABILITY"
    } else if read_score >= 50.0 {
        "MODERATE_READABILITY"
    } else {
        "LOW_READABILITY"
    };

    let overall = ((res_score * 0.30) + (light_score * 0.35) + (read_score * 0.35)).round();
    let overall_grade = if overall >= 80.0 {
        "EXCELLENT"
    } else if overall >= 62.0 {
        "GOOD"
    } else if overall >= 42.0 {
        "FAIR"
    } else {
        "POOR"
    };

    json!({
        "overall_score": overall,
        "overall_grade": overall_grade,
        "resolution": {
            "width": s.width,
            "height": s.height,
            "megapixels": (megapixels * 100.0).round() / 100.0,
            "score": res_score,
            "grade": res_grade,
        },
        "lighting": {
            "mean_luminance": (s.mean_luma * 10.0).round() / 10.0,
            "contrast_stddev": (s.std_luma * 10.0).round() / 10.0,
            "dark_clipped_pct": (s.dark_clip_ratio * 1000.0).round() / 10.0,
            "bright_clipped_pct": (s.bright_clip_ratio * 1000.0).round() / 10.0,
            "score": light_score,
            "condition": light_condition,
        },
        "readability": {
            "sharpness_index": (s.laplacian_sharpness * 10.0).round() / 10.0,
            "dynamic_range": (s.p95_luma - s.p5_luma).round(),
            "score": read_score,
            "grade": read_grade,
        },
    })
}

/// Full Image Quality Analysis + Archival Damage Classification (light/medium/heavy) + Conservation/Healing Suggestions.
pub fn analyze_image_quality_and_conservation(path: &Path) -> Result<Value, String> {
    let img = load_rgb_image(path)?;
    let s = compute_pixel_stats(&img);
    let quality = quality_scores_from_stats(&s);

    let faded_lvl = DamageLevel::from_score(s.faded_score, 0.28, 0.48, 0.68);
    let aging_lvl = DamageLevel::from_score(s.aging_score, 0.22, 0.44, 0.66);
    let mold_lvl = DamageLevel::from_score(s.mold_score, 0.14, 0.34, 0.58);
    let tear_lvl = DamageLevel::from_score(s.tear_score, 0.16, 0.36, 0.60);

    let max_rank = faded_lvl
        .rank()
        .max(aging_lvl.rank())
        .max(mold_lvl.rank())
        .max(tear_lvl.rank());
    let overall_damage_level = match max_rank {
        3 => "heavy",
        2 => "medium",
        1 => "light",
        _ => "none",
    };

    let mut healing_suggestions: Vec<Value> = Vec::new();
    if mold_lvl != DamageLevel::None {
        healing_suggestions.push(json!({
            "issue": "mold",
            "severity": mold_lvl.as_str(),
            "treatment": "Fungal Removal & Controlled Drying",
            "actions": [
                "Isolate/quarantine the item immediately from healthy archival holdings.",
                "Perform controlled drying in a low-humidity chamber (45–50% RH, 18–20°C) until spores become dormant.",
                "Use a soft brush with HEPA-filtered archival micro-vacuum for dry fungal removal.",
                if mold_lvl == DamageLevel::Heavy {
                    "Apply conservator-supervised ethanol/antifungal vapor sterilization and consolidate weakened paper fibers."
                } else {
                    "Re-house in acid-free buffered enclosure with silica moisture monitoring."
                },
            ],
        }));
    }
    if tear_lvl != DamageLevel::None {
        healing_suggestions.push(json!({
            "issue": "tear",
            "severity": tear_lvl.as_str(),
            "treatment": "Physical Mending & Structural Support",
            "actions": [
                "Flatten gently under controlled humidification and archival blotters.",
                "Reinforce tears using reversible Japanese Kozo tissue and wheat-starch paste.",
                if tear_lvl == DamageLevel::Heavy {
                    "Perform full archival lining or polyester (Melinex/Mylar) encapsulation on rigid acid-free board."
                } else {
                    "Store flat in an archival polyester sleeve to prevent edge propagation."
                },
            ],
        }));
    }
    if aging_lvl != DamageLevel::None {
        healing_suggestions.push(json!({
            "issue": "aging",
            "severity": aging_lvl.as_str(),
            "treatment": "Deacidification, Protective Coating & Climate Stabilization",
            "actions": [
                "Test paper pH and apply non-aqueous or aqueous deacidification to halt acid hydrolysis/yellowing.",
                "Apply reversible archival protective sizing/coating (e.g. methylcellulose) to stabilize brittle fibers.",
                "Store in lignin-free, buffered archival folders inside climate-controlled dark storage (18–20°C, 45% RH).",
            ],
        }));
    }
    if faded_lvl != DamageLevel::None {
        healing_suggestions.push(json!({
            "issue": "faded",
            "severity": faded_lvl.as_str(),
            "treatment": "UV Protection, High-DPI Master Scan & Digital Contrast Recovery",
            "actions": [
                "Eliminate UV/daylight exposure; store in opaque archival boxes and display only under <= 50 lux UV-filtered lighting.",
                "Create a lossless high-DPI archival master scan (minimum 400–600 DPI) before further ink degradation.",
                "Use `arkib_enhance_image` (mode='auto' or 'manuscript_ocr') for non-destructive digital legibility recovery.",
            ],
        }));
    }
    if quality["overall_score"].as_f64().unwrap_or(100.0) < 62.0 {
        healing_suggestions.push(json!({
            "issue": "digital_capture_quality",
            "severity": if quality["overall_score"].as_f64().unwrap_or(0.0) < 42.0 { "heavy" } else { "medium" },
            "treatment": "Digital Re-Capture & Automated Quality Enhancement",
            "actions": [
                "Re-scan with even diffuse overhead lighting at >= 400 DPI if physical item is accessible.",
                "Run `arkib_enhance_image` to correct lighting, remove yellowing cast, and sharpen text edges.",
            ],
        }));
    }
    if healing_suggestions.is_empty() {
        healing_suggestions.push(json!({
            "issue": "preventive_care",
            "severity": "none",
            "treatment": "Standard Preventive Archival Preservation",
            "actions": [
                "Item shows good digital quality and minimal visible physical deterioration.",
                "Maintain standard archival storage (18–20°C, 45–50% RH, acid-free folders) and periodic SHA-256 checksum audits.",
            ],
        }));
    }

    Ok(json!({
        "file": path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
        "image_quality": quality,
        "damage_assessment": {
            "overall_severity": overall_damage_level,
            "tear": { "level": tear_lvl.as_str(), "score": (s.tear_score * 100.0).round() / 100.0 },
            "faded": { "level": faded_lvl.as_str(), "score": (s.faded_score * 100.0).round() / 100.0 },
            "mold": { "level": mold_lvl.as_str(), "score": (s.mold_score * 100.0).round() / 100.0 },
            "aging": { "level": aging_lvl.as_str(), "score": (s.aging_score * 100.0).round() / 100.0 },
        },
        "conservation_healing_suggestions": healing_suggestions,
        "enhancement_recommended": max_rank >= 1 || quality["overall_score"].as_f64().unwrap_or(100.0) < 68.0,
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct UpscaleSpec {
    scale: u32,
    anime_model: bool,
    force_deblur: bool,
}

fn parse_upscale_mode(mode_clean: &str) -> Option<UpscaleSpec> {
    match mode_clean {
        "ai_upscale_2x" | "upscale_2x" | "upscale" | "ai_upscale" => Some(UpscaleSpec {
            scale: 2,
            anime_model: false,
            force_deblur: false,
        }),
        "ai_upscale_4x" | "upscale_4x" | "4x" => Some(UpscaleSpec {
            scale: 4,
            anime_model: false,
            force_deblur: false,
        }),
        "restormer_upscale_4x" | "deblur_upscale_4x" | "deblur_restore" => Some(UpscaleSpec {
            scale: 4,
            anime_model: false,
            force_deblur: true,
        }),
        "ai_upscale_anime" | "upscale_anime" | "ai_upscale_graphic" => Some(UpscaleSpec {
            scale: 4,
            anime_model: true,
            force_deblur: false,
        }),
        _ => None,
    }
}

/// Discover optional Stage-1 Restormer ONNX deblurring/denoising model in `models/`.
fn find_restormer_onnx_model(cfg: &AppConfig) -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("RESTORMER_ONNX_PATH") {
        let p = PathBuf::from(env_p.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let models_dir = cfg.project_root.join("models");
    for name in [
        "restormer_deblur.onnx",
        "restormer_denoise.onnx",
        "restormer.onnx",
    ] {
        let p = models_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(entries) = fs::read_dir(&models_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let fname = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if p.is_file() && fname.starts_with("restormer") && fname.ends_with(".onnx") {
                return Some(p);
            }
        }
    }
    None
}

/// Stage 1: Native Rust tiled ONNX Restormer deblurring & denoising (1:1 scale, 8px-aligned tiles).
fn run_restormer_onnx_deblur(
    cfg: &AppConfig,
    model_path: &Path,
    orig: &DynamicImage,
) -> Result<(DynamicImage, String), String> {
    let env = ort::init_from(&cfg.ort_dylib_path)
        .map_err(|e| format!("ORT init error: {e}"))?
        .build()
        .map_err(|e| format!("ORT env build error: {e}"))?;
    let mut sess = Session::builder(&env)
        .map_err(|e| format!("ORT Restormer builder error: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| format!("ORT Restormer opt error: {e}"))?
        .with_intra_threads(4)
        .map_err(|e| format!("ORT Restormer threads error: {e}"))?
        .commit_from_file(model_path)
        .map_err(|e| format!("ORT Restormer load error: {e}"))?;

    let input_name = sess
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "input".to_string());

    let max_in = 1024u32;
    let prep = if orig.width() > max_in || orig.height() > max_in {
        orig.resize(max_in, max_in, FilterType::Lanczos3)
    } else {
        orig.clone()
    };
    let rgb = prep.to_rgb8();
    let (w, h) = rgb.dimensions();

    // Tiled 256x256 inference with 16px overlap & 8px multiple padding for Restormer U-Net
    let tile = 256u32;
    let pad = 16u32;
    let mut canvas = RgbImage::new(w, h);

    let mut y0 = 0u32;
    while y0 < h {
        let mut x0 = 0u32;
        while x0 < w {
            let x1 = (x0 + tile).min(w);
            let y1 = (y0 + tile).min(h);
            let px0 = x0.saturating_sub(pad);
            let py0 = y0.saturating_sub(pad);
            let px1 = (x1 + pad).min(w);
            let py1 = (y1 + pad).min(h);
            let raw_w = (px1 - px0) as usize;
            let raw_h = (py1 - py0) as usize;
            let tw = raw_w.div_ceil(8) * 8;
            let th = raw_h.div_ceil(8) * 8;

            let mut data = vec![0.0f32; 3 * th * tw];
            for ty in 0..th {
                let sy = py0 + (ty.min(raw_h - 1)) as u32;
                for tx in 0..tw {
                    let sx = px0 + (tx.min(raw_w - 1)) as u32;
                    let p = rgb.get_pixel(sx, sy).0;
                    let idx = ty * tw + tx;
                    data[idx] = f32::from(p[0]) / 255.0;
                    data[th * tw + idx] = f32::from(p[1]) / 255.0;
                    data[2 * th * tw + idx] = f32::from(p[2]) / 255.0;
                }
            }
            let tensor = Tensor::from_array(([1usize, 3, th, tw], data))
                .map_err(|e| format!("ORT Restormer tensor error: {e}"))?;
            let outputs = sess
                .run(ort::inputs![input_name.as_str() => tensor])
                .map_err(|e| format!("ORT Restormer run error: {e}"))?;
            let (shape, out_slice) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("ORT Restormer extract error: {e}"))?;
            if shape.len() != 4 {
                return Err("Unexpected Restormer ONNX output shape".to_string());
            }
            let oh = shape[2] as usize;
            let ow = shape[3] as usize;
            let plane = oh * ow;

            let crop_x = (x0 - px0) as usize;
            let crop_y = (y0 - py0) as usize;
            let copy_w = (x1 - x0) as usize;
            let copy_h = (y1 - y0) as usize;
            for cy in 0..copy_h {
                for cx in 0..copy_w {
                    let sy = (crop_y + cy).min(oh - 1);
                    let sx = (crop_x + cx).min(ow - 1);
                    let idx = sy * ow + sx;
                    let r = (out_slice[idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let g = (out_slice[plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let b = (out_slice[2 * plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    canvas.put_pixel(x0 + cx as u32, y0 + cy as u32, Rgb([r, g, b]));
                }
            }
            x0 += tile;
        }
        y0 += tile;
    }

    let mname = model_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("restormer.onnx");
    Ok((
        DynamicImage::ImageRgb8(canvas),
        format!("Restormer ONNX ({mname})"),
    ))
}

/// Discover local Vulkan Real-ESRGAN / Upscayl binary + models directory.
fn find_vulkan_upscaler(cfg: &AppConfig) -> Option<(PathBuf, PathBuf)> {
    let mut candidates: Vec<(PathBuf, PathBuf)> = vec![
        (
            cfg.project_root
                .join("tools")
                .join("upscaler")
                .join("realesrgan-ncnn-vulkan.exe"),
            cfg.project_root
                .join("tools")
                .join("upscaler")
                .join("models"),
        ),
        (
            cfg.project_root
                .join("tools")
                .join("upscaler")
                .join("upscayl-bin.exe"),
            cfg.project_root
                .join("tools")
                .join("upscaler")
                .join("models"),
        ),
    ];
    for env_key in ["ProgramFiles", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(env_key) {
            let root = PathBuf::from(base).join("Upscayl").join("resources");
            candidates.push((
                root.join("bin").join("upscayl-bin.exe"),
                root.join("models"),
            ));
            let prog = PathBuf::from(std::env::var(env_key).unwrap_or_default())
                .join("Programs")
                .join("Upscayl")
                .join("resources");
            candidates.push((
                prog.join("bin").join("upscayl-bin.exe"),
                prog.join("models"),
            ));
        }
    }
    for (bin, models_dir) in candidates {
        if bin.is_file() && models_dir.is_dir() {
            return Some((bin, models_dir));
        }
    }
    None
}

/// Discover an optional in-process ONNX Super-Resolution model in `models/`.
fn find_onnx_sr_model(cfg: &AppConfig) -> Option<PathBuf> {
    let models_dir = cfg.project_root.join("models");
    for name in [
        "realesr_general_x4v3.onnx",
        "realesr-general-x4v3.onnx",
        "realesrgan_x4plus.onnx",
        "span_x4.onnx",
        "upscaler.onnx",
    ] {
        let p = models_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn run_vulkan_upscale(
    bin: &Path,
    models_dir: &Path,
    orig: &DynamicImage,
    spec: UpscaleSpec,
) -> Result<(DynamicImage, String), String> {
    let (ow, oh) = orig.dimensions();
    // Guard against excessive output memory on huge scans: cap input to 1024px for 4x (max 4096px out)
    let max_in = if spec.scale >= 4 { 1024 } else { 1536 };
    let prep = if ow > max_in || oh > max_in {
        orig.resize(max_in, max_in, FilterType::Lanczos3)
    } else {
        orig.clone()
    };

    let tmp_dir = std::env::temp_dir().join(format!("arkib_sr_{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("Create temp SR dir failed: {e}"))?;
    let in_file = tmp_dir.join("in.png");
    let out_file = tmp_dir.join("out.png");
    prep.save(&in_file)
        .map_err(|e| format!("Write temp SR input failed: {e}"))?;

    let model_name = if spec.anime_model && models_dir.join("realesrgan-x4plus-anime.bin").is_file()
    {
        "realesrgan-x4plus-anime"
    } else if models_dir.join("realesrgan-x4plus.bin").is_file() {
        "realesrgan-x4plus"
    } else if models_dir.join("ultrasharp-4x.bin").is_file() {
        "ultrasharp-4x"
    } else {
        "realesrgan-x4plus"
    };

    let status = Command::new(bin)
        .arg("-i")
        .arg(&in_file)
        .arg("-o")
        .arg(&out_file)
        .arg("-n")
        .arg(model_name)
        .arg("-m")
        .arg(models_dir)
        .arg("-s")
        .arg("4")
        .arg("-t")
        .arg("200")
        .arg("-g")
        .arg("0")
        .output()
        .map_err(|e| format!("Failed launching Vulkan upscaler: {e}"))?;

    if !status.status.success() || !out_file.is_file() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(format!("Vulkan upscaler failed: {}", stderr.trim()));
    }

    let mut upscaled = image::open(&out_file)
        .map_err(|e| format!("Failed reading Vulkan upscaled output: {e}"))?
        .to_rgb8();
    let _ = fs::remove_dir_all(&tmp_dir);

    let mut dyn_img = DynamicImage::ImageRgb8(upscaled);
    if spec.scale == 2 {
        let target_w = (prep.width() * 2).max(1);
        let target_h = (prep.height() * 2).max(1);
        dyn_img = dyn_img.resize_exact(target_w, target_h, FilterType::Lanczos3);
    } else {
        // Rebind to satisfy borrow checker cleanly
        upscaled = dyn_img.to_rgb8();
        dyn_img = DynamicImage::ImageRgb8(upscaled);
    }

    Ok((dyn_img, format!("Real-ESRGAN Vulkan GPU ({model_name})")))
}

fn run_onnx_sr_upscale(
    cfg: &AppConfig,
    model_path: &Path,
    orig: &DynamicImage,
    spec: UpscaleSpec,
) -> Result<(DynamicImage, String), String> {
    let env = ort::init_from(&cfg.ort_dylib_path)
        .map_err(|e| format!("ORT init error: {e}"))?
        .build()
        .map_err(|e| format!("ORT env build error: {e}"))?;
    let mut sess = Session::builder(&env)
        .map_err(|e| format!("ORT SR builder error: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| format!("ORT SR opt error: {e}"))?
        .with_intra_threads(4)
        .map_err(|e| format!("ORT SR threads error: {e}"))?
        .commit_from_file(model_path)
        .map_err(|e| format!("ORT SR load error: {e}"))?;

    let input_name = sess
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "input".to_string());

    let max_in = 768u32;
    let prep = if orig.width() > max_in || orig.height() > max_in {
        orig.resize(max_in, max_in, FilterType::Lanczos3)
    } else {
        orig.clone()
    };
    let rgb = prep.to_rgb8();
    let (w, h) = rgb.dimensions();

    // Tiled 128x128 inference with 8px overlap to keep RAM low and avoid seams
    let tile = 128u32;
    let pad = 8u32;
    let mut out_img: Option<RgbImage> = None;
    let mut detected_scale = 4u32;

    let mut y0 = 0u32;
    while y0 < h {
        let mut x0 = 0u32;
        while x0 < w {
            let x1 = (x0 + tile).min(w);
            let y1 = (y0 + tile).min(h);
            let px0 = x0.saturating_sub(pad);
            let py0 = y0.saturating_sub(pad);
            let px1 = (x1 + pad).min(w);
            let py1 = (y1 + pad).min(h);
            let tw = (px1 - px0) as usize;
            let th = (py1 - py0) as usize;

            let mut data = vec![0.0f32; 3 * th * tw];
            for ty in 0..th {
                for tx in 0..tw {
                    let p = rgb.get_pixel(px0 + tx as u32, py0 + ty as u32).0;
                    let idx = ty * tw + tx;
                    data[idx] = f32::from(p[0]) / 255.0;
                    data[th * tw + idx] = f32::from(p[1]) / 255.0;
                    data[2 * th * tw + idx] = f32::from(p[2]) / 255.0;
                }
            }
            let tensor = Tensor::from_array(([1usize, 3, th, tw], data))
                .map_err(|e| format!("ORT SR tensor error: {e}"))?;
            let outputs = sess
                .run(ort::inputs![input_name.as_str() => tensor])
                .map_err(|e| format!("ORT SR run error: {e}"))?;
            let (shape, out_slice) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("ORT SR extract error: {e}"))?;
            if shape.len() != 4 {
                return Err("Unexpected ONNX SR output shape".to_string());
            }
            let oh = shape[2] as usize;
            let ow = shape[3] as usize;
            let sc = ((ow / tw.max(1)) as u32).max(1);
            detected_scale = sc;
            let canvas = out_img.get_or_insert_with(|| RgbImage::new(w * sc, h * sc));

            let crop_x = ((x0 - px0) * sc) as usize;
            let crop_y = ((y0 - py0) * sc) as usize;
            let copy_w = ((x1 - x0) * sc) as usize;
            let copy_h = ((y1 - y0) * sc) as usize;
            let plane = oh * ow;
            for cy in 0..copy_h {
                for cx in 0..copy_w {
                    let sy = (crop_y + cy).min(oh - 1);
                    let sx = (crop_x + cx).min(ow - 1);
                    let idx = sy * ow + sx;
                    let r = (out_slice[idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let g = (out_slice[plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    let b = (out_slice[2 * plane + idx].clamp(0.0, 1.0) * 255.0).round() as u8;
                    canvas.put_pixel(x0 * sc + cx as u32, y0 * sc + cy as u32, Rgb([r, g, b]));
                }
            }
            x0 += tile;
        }
        y0 += tile;
    }

    let mut dyn_img = DynamicImage::ImageRgb8(out_img.unwrap_or(rgb));
    if spec.scale != detected_scale {
        let tw = (w * spec.scale).max(1);
        let th = (h * spec.scale).max(1);
        dyn_img = dyn_img.resize_exact(tw, th, FilterType::Lanczos3);
    }
    let mname = model_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("onnx-sr");
    Ok((dyn_img, format!("Native Rust ONNX Runtime ({mname})")))
}

/// Hybrid 3-Tier Neural Super-Resolution:
/// 1) Real-ESRGAN / Upscayl Vulkan GPU (`tools/upscaler/realesrgan-ncnn-vulkan.exe` or installed Upscayl)
/// 2) In-process Native Rust ONNX Super-Resolution (`models/realesr*.onnx` via `ort`)
/// 3) Clean Native Rust Lanczos3 + Unsharp detail fallback
fn run_hybrid_upscale(
    cfg: &AppConfig,
    orig: &DynamicImage,
    spec: UpscaleSpec,
) -> (DynamicImage, String, Vec<&'static str>) {
    if let Some((bin, models_dir)) = find_vulkan_upscaler(cfg)
        && let Ok((img, engine_label)) = run_vulkan_upscale(&bin, &models_dir, orig, spec)
    {
        return (
            img,
            engine_label,
            vec!["realesrgan_vulkan_gpu_super_resolution"],
        );
    }
    if let Some(onnx_path) = find_onnx_sr_model(cfg)
        && let Ok((img, engine_label)) = run_onnx_sr_upscale(cfg, &onnx_path, orig, spec)
    {
        return (img, engine_label, vec!["ort_onnx_neural_super_resolution"]);
    }
    let tw = (orig.width() * spec.scale).clamp(1, 4096);
    let th = (orig.height() * spec.scale).clamp(1, 4096);
    let resized = orig.resize_exact(tw, th, FilterType::Lanczos3).to_rgb8();
    let sharpened = unsharp_mask_rgb(&resized, 1.55);
    (
        DynamicImage::ImageRgb8(sharpened),
        "Native Rust Lanczos3 Fallback".to_string(),
        vec!["lanczos3_upscale", "unsharp_mask_detail_boost"],
    )
}

/// Native Rust archival image enhancement & hybrid neural AI super-resolution pipeline.
pub fn enhance_archival_image(
    cfg: &AppConfig,
    image_path: &Path,
    mode: &str,
) -> Result<Value, String> {
    enhance_archival_image_with_faces(cfg, image_path, mode, &[])
}

pub fn enhance_archival_image_with_faces(
    cfg: &AppConfig,
    image_path: &Path,
    mode: &str,
    face_boxes: &[[i32; 4]],
) -> Result<Value, String> {
    let orig = load_rgb_image(image_path)?;
    let (before_w, before_h) = orig.dimensions();
    let before_stats = compute_pixel_stats(&orig);
    let before_quality = quality_scores_from_stats(&before_stats);

    let mode_clean = mode.trim().to_ascii_lowercase();
    let mut pipeline_stages: Vec<String> = Vec::new();
    let mut ocr_ready_dyn: Option<DynamicImage> = None;
    let mut signboard_roi_dyn: Option<DynamicImage> = None;
    let mut faces_restored_count: Option<usize> = None;
    let mut codeformer_weight_used: Option<f64> = None;
    let domain_report = classify_image_domain(&orig.to_rgb8());
    let mut scene_text_diverted = false;
    let (enhanced_dyn, upscale_engine, steps_applied, scale_factor) =
        if matches!(
            mode_clean.as_str(),
            "face_restore" | "portrait_restore" | "codeformer" | "face_enhance"
        ) {
            let fr_out = run_face_restore_pipeline(cfg, &orig, face_boxes);
            pipeline_stages.extend(fr_out.stages);
            faces_restored_count = Some(fr_out.faces_restored);
            codeformer_weight_used = Some(fr_out.fidelity_weight);
            (
                fr_out.restored_image,
                fr_out.engine_label,
                fr_out.steps,
                fr_out.scale_factor,
            )
        } else if matches!(
            mode_clean.as_str(),
            "jawi_ink_contrast" | "manuscript_ocr" | "jawi_manuscript" | "jawi_restore"
        ) {
            // Never trust prompts blindly: divert natural outdoor/signage photos away from manuscript background division!
            let jawi_out = if domain_report.is_natural_scene {
                scene_text_diverted = true;
                run_scene_text_signage_pipeline(&orig, &domain_report)
            } else {
                run_jawi_manuscript_pipeline(cfg, &orig)
            };
            pipeline_stages.extend(jawi_out.stages);
            ocr_ready_dyn = Some(jawi_out.ocr_ready_copy);
            signboard_roi_dyn = jawi_out.signboard_roi_copy;
            (
                jawi_out.visual_archival_copy,
                jawi_out.engine_label,
                jawi_out.steps,
                1u32,
            )
        } else if let Some(spec) = parse_upscale_mode(&mode_clean) {
            let mut all_steps: Vec<&'static str> = Vec::new();
            let mut engine_parts: Vec<String> = Vec::new();

            // Stage 1 (Smart-Routed): Deblur & Denoise via Restormer ONNX (or fast pre-deblur when blurry)
            let is_blurry = before_stats.laplacian_sharpness < 12.0;
            let stage1_img = if spec.force_deblur || is_blurry {
                if let Some(restormer_path) = find_restormer_onnx_model(cfg) {
                    match run_restormer_onnx_deblur(cfg, &restormer_path, &orig) {
                        Ok((deblurred, lbl)) => {
                            all_steps.push("restormer_onnx_deblur_denoise");
                            engine_parts.push(lbl.clone());
                            pipeline_stages.push(format!("Stage 1 · {lbl} (deblur & denoise)"));
                            deblurred
                        }
                        Err(_) => orig.clone(),
                    }
                } else {
                    let pre = unsharp_mask_rgb(&orig.to_rgb8(), 1.15);
                    all_steps.push("archival_pre_deblur_filter");
                    pipeline_stages.push(
                        "Stage 1 · Native Rust Pre-Deblur (drop models/restormer_deblur.onnx to enable neural Restormer)"
                            .to_string(),
                    );
                    DynamicImage::ImageRgb8(pre)
                }
            } else {
                pipeline_stages
                    .push("Stage 1 · Deblur skipped (smart router: image already sharp)".to_string());
                orig.clone()
            };

            // Stage 2: Neural Super-Resolution (Real-ESRGAN Vulkan GPU / ONNX SR / Lanczos3)
            let (up_img, sr_label, sr_steps) = run_hybrid_upscale(cfg, &stage1_img, spec);
            all_steps.extend(sr_steps);
            engine_parts.push(sr_label.clone());
            pipeline_stages.push(format!("Stage 2 · {sr_label} ({}× super-resolution)", spec.scale));

            // Stage 3: Final Contrast & Sharpness Polish (OpenCV-equivalent in Native Rust, <15ms)
            let mut polished = autocontrast_rgb(&up_img.to_rgb8(), 0.6);
            polished = unsharp_mask_rgb(&polished, 0.38);
            all_steps.push("archival_contrast_sharpness_polish");
            engine_parts.push("Archival Contrast & Sharpen".to_string());
            pipeline_stages
                .push("Stage 3 · Archival Contrast & Sharpness Adjustment (Native Rust)".to_string());

            (
                DynamicImage::ImageRgb8(polished),
                engine_parts.join(" → "),
                all_steps,
                spec.scale,
            )
        } else {
            let mut rgb = orig.to_rgb8();
            let mut steps: Vec<&str> = Vec::new();

            // 1. De-yellowing / Gray-World White Balance (when aging/yellowing detected or requested)
            if mode_clean == "deyellow_restore"
                || (matches!(mode_clean.as_str(), "" | "auto" | "manuscript_ocr")
                    && before_stats.aging_score >= 0.22)
            {
                rgb = white_balance_deyellow(&rgb, 0.72);
                steps.push("gray_world_deyellow_white_balance");
            }

            // 2. Adaptive Gamma / Lighting Exposure Correction
            let gamma = if before_stats.mean_luma < 85.0 {
                0.72
            } else if before_stats.mean_luma > 205.0 {
                1.32
            } else if mode_clean == "contrast_lighting" {
                0.88
            } else {
                1.0
            };
            if (gamma - 1.0_f64).abs() > 0.01 {
                rgb = apply_gamma(&rgb, gamma);
                steps.push("adaptive_gamma_lighting_correction");
            }

            // 3. Percentile Autocontrast Stretch (1.5% cutoff)
            let cutoff = if mode_clean == "manuscript_ocr" {
                2.0
            } else {
                1.2
            };
            rgb = autocontrast_rgb(&rgb, cutoff);
            steps.push("percentile_autocontrast_stretch");

            // 4. Unsharp Masking (sharpens faded text strokes & fine architectural detail)
            let sharpen_amt = if mode_clean == "manuscript_ocr" {
                1.75
            } else if mode_clean == "denoise_sharpen" {
                1.60
            } else {
                1.45
            };
            rgb = unsharp_mask_rgb(&rgb, sharpen_amt);
            steps.push("unsharp_mask_readability_boost");

            (
                DynamicImage::ImageRgb8(rgb),
                "Native Rust Archival Pipeline".to_string(),
                steps,
                1u32,
            )
        };

    let (after_w, after_h) = enhanced_dyn.dimensions();
    let after_stats = compute_pixel_stats(&enhanced_dyn);
    let after_quality = quality_scores_from_stats(&after_stats);

    let local_out_dir = cfg
        .project_root
        .join("data")
        .join("processed")
        .join("enhanced");
    fs::create_dir_all(&local_out_dir).map_err(|e| format!("Create enhanced dir failed: {e}"))?;
    let lc_out_dir = cfg.librechat_dir.join("images").join("enhanced");
    let _ = fs::create_dir_all(&lc_out_dir);

    let stem = profile_slug(
        image_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image"),
    );
    let short = &Uuid::new_v4().simple().to_string()[..6];
    let safe_stem = if stem.is_empty() { "image" } else { &stem };
    let before_name = format!("{safe_stem}_before_{short}.jpg");
    let out_name = format!("{safe_stem}_enhanced_{short}.jpg");

    let before_jpeg = encode_jpeg(&orig, 90)?;
    fs::write(local_out_dir.join(&before_name), &before_jpeg)
        .map_err(|e| format!("Save original preview failed: {e}"))?;
    let _ = fs::write(lc_out_dir.join(&before_name), &before_jpeg);

    let jpeg = encode_jpeg(&enhanced_dyn, 94)?;
    fs::write(local_out_dir.join(&out_name), &jpeg)
        .map_err(|e| format!("Save enhanced image failed: {e}"))?;
    let _ = fs::write(lc_out_dir.join(&out_name), &jpeg);

    let port = cfg.port;
    let orig_url = format!("http://localhost:{port}/media/enhanced/{before_name}");
    let enh_url = format!("http://localhost:{port}/media/enhanced/{out_name}");

    let mut ocr_ready_name: Option<String> = None;
    let mut ocr_ready_url: Option<String> = None;
    if let Some(ocr_img) = ocr_ready_dyn {
        let oname = format!("{safe_stem}_ocr_ready_{short}.jpg");
        if let Ok(ojpeg) = encode_jpeg(&ocr_img, 94)
            && fs::write(local_out_dir.join(&oname), &ojpeg).is_ok()
        {
            let _ = fs::write(lc_out_dir.join(&oname), &ojpeg);
            ocr_ready_url = Some(format!("http://localhost:{port}/media/enhanced/{oname}"));
            ocr_ready_name = Some(oname);
        }
    }

    let mut signboard_roi_name: Option<String> = None;
    let mut signboard_roi_url: Option<String> = None;
    if let Some(roi_img) = signboard_roi_dyn {
        let rname = format!("{safe_stem}_signboard_roi_{short}.jpg");
        if let Ok(rjpeg) = encode_jpeg(&roi_img, 94)
            && fs::write(local_out_dir.join(&rname), &rjpeg).is_ok()
        {
            let _ = fs::write(lc_out_dir.join(&rname), &rjpeg);
            signboard_roi_url = Some(format!("http://localhost:{port}/media/enhanced/{rname}"));
            signboard_roi_name = Some(rname);
        }
    }

    let display_instruction = if scene_text_diverted {
        "Scene Photo Detected: Display ![Before · Original](original_image_url) and ![After · Enhanced](enhanced_image_url). Do NOT output a redundant Before/After table when metrics are identical—state concisely 'Scene Photo Detected · Original Preserved (No Destructive Filter Needed)'. If signboard_roi_image_url is present, display ![Cropped Signboard ROI](signboard_roi_image_url) right below and transcribe the Jawi + Rumi text visible on the signboard."
    } else {
        "Display BOTH Before and After images side-by-side using ![Before · Original](original_image_url) and ![After · Enhanced](enhanced_image_url), followed by a clean Markdown table (| Metric | Before | After |) using plain readable labels (no raw variable names)."
    };

    let mut resp = json!({
        "status": "enhanced",
        "mode": if mode_clean.is_empty() { "auto" } else { &mode_clean },
        "scene_text_preserved": scene_text_diverted,
        "upscale_engine": upscale_engine,
        "pipeline_stages": pipeline_stages,
        "scale_factor": scale_factor,
        "before_dimensions": format!("{before_w}x{before_h}"),
        "after_dimensions": format!("{after_w}x{after_h}"),
        "steps_applied": steps_applied,
        "original_filename": before_name,
        "original_image_url": orig_url,
        "enhanced_filename": out_name,
        "enhanced_image_url": enh_url,
        "before_quality": before_quality,
        "after_quality": after_quality,
        "display_instruction": display_instruction,
    });
    if let (Some(oname), Some(ourl), Some(obj)) = (ocr_ready_name, ocr_ready_url, resp.as_object_mut()) {
        obj.insert("ocr_ready_filename".to_string(), Value::String(oname));
        obj.insert("ocr_ready_image_url".to_string(), Value::String(ourl));
    }
    if let (Some(rname), Some(rurl), Some(obj)) = (signboard_roi_name, signboard_roi_url, resp.as_object_mut()) {
        obj.insert("signboard_roi_filename".to_string(), Value::String(rname));
        obj.insert("signboard_roi_image_url".to_string(), Value::String(rurl));
    }
    if let (Some(fcount), Some(fw), Some(obj)) = (faces_restored_count, codeformer_weight_used, resp.as_object_mut()) {
        obj.insert("faces_restored_count".to_string(), Value::from(fcount));
        obj.insert("codeformer_fidelity_weight".to_string(), Value::from((fw * 100.0).round() / 100.0));
        obj.insert(
            "archival_notice".to_string(),
            Value::String(
                "Visual Restoration Copy (AI-Assisted Face Enhancement) — always run biometric face matching on the untouched original photo."
                    .to_string(),
            ),
        );
    }
    Ok(resp)
}

// ─── 5-Step Jawi Manuscript Enhancement Pipeline (Fast, Zero-Hallucination) ──

struct JawiPipelineOutput {
    visual_archival_copy: DynamicImage,
    ocr_ready_copy: DynamicImage,
    signboard_roi_copy: Option<DynamicImage>,
    engine_label: String,
    stages: Vec<String>,
    steps: Vec<&'static str>,
}

fn find_nafnet_onnx_model(cfg: &AppConfig) -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("NAFNET_ONNX_PATH") {
        let p = PathBuf::from(env_p.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let models_dir = cfg.project_root.join("models");
    for name in ["nafnet_sidd.onnx", "nafnet_denoise.onnx", "nafnet.onnx"] {
        let p = models_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Step 1a: Estimate small document skew (-8°..+8°, 0.5° step) via horizontal ink-projection variance.
fn estimate_jawi_skew_deg(rgb: &RgbImage) -> f32 {
    let (w, h) = rgb.dimensions();
    if w < 32 || h < 32 {
        return 0.0;
    }
    let scale = (320.0 / (w.max(h) as f32)).min(1.0);
    let sw = ((w as f32 * scale).round() as u32).max(24);
    let sh = ((h as f32 * scale).round() as u32).max(24);
    let small = DynamicImage::ImageRgb8(rgb.clone())
        .resize_exact(sw, sh, FilterType::Triangle)
        .to_luma8();

    let mut sum = 0u64;
    for p in small.pixels() {
        sum += u64::from(p.0[0]);
    }
    let mean = (sum as f32) / ((sw * sh) as f32);
    let thresh = (mean * 0.82).clamp(40.0, 210.0) as u8;

    let mut ink_pts: Vec<(f32, f32)> = Vec::new();
    let cx = (sw as f32) * 0.5;
    let cy = (sh as f32) * 0.5;
    for y in 0..sh {
        for x in 0..sw {
            if small.get_pixel(x, y).0[0] < thresh {
                ink_pts.push((x as f32 - cx, y as f32 - cy));
            }
        }
    }
    if ink_pts.len() < 40 {
        return 0.0;
    }

    let mut best_angle = 0.0f32;
    let mut best_var = -1.0f64;
    let bins = sh as usize;
    let mut hist = vec![0u32; bins];

    let mut deg = -8.0f32;
    while deg <= 8.01 {
        let rad = deg.to_radians();
        let sin_a = rad.sin();
        let cos_a = rad.cos();
        hist.fill(0);
        for &(dx, dy) in &ink_pts {
            let ry = (dx * sin_a + dy * cos_a + cy).round() as isize;
            if ry >= 0 && (ry as usize) < bins {
                hist[ry as usize] += 1;
            }
        }
        let n = bins as f64;
        let mean_h = hist.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
        let var = hist
            .iter()
            .map(|&v| {
                let d = f64::from(v) - mean_h;
                d * d
            })
            .sum::<f64>()
            / n;
        if var > best_var {
            best_var = var;
            best_angle = deg;
        }
        deg += 0.5;
    }
    if best_angle.abs() < 0.5 { 0.0 } else { best_angle }
}

/// Step 1b: Bilinear rotation filled with median paper background color (no black triangles).
fn rotate_rgb_bilinear(rgb: &RgbImage, deg: f32, bg: Rgb<u8>) -> RgbImage {
    let (w, h) = rgb.dimensions();
    let rad = (-deg).to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let cx = (w as f32) * 0.5;
    let cy = (h as f32) * 0.5;
    let wf = w as f32;
    let hf = h as f32;

    ImageBuffer::from_fn(w, h, |x, y| {
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        let sx = dx * cos_a - dy * sin_a + cx;
        let sy = dx * sin_a + dy * cos_a + cy;
        if sx < 0.0 || sy < 0.0 || sx >= wf - 1.0 || sy >= hf - 1.0 {
            return bg;
        }
        let x0 = sx.floor() as u32;
        let y0 = sy.floor() as u32;
        let fx = sx - x0 as f32;
        let fy = sy - y0 as f32;
        let p00 = rgb.get_pixel(x0, y0).0;
        let p10 = rgb.get_pixel(x0 + 1, y0).0;
        let p01 = rgb.get_pixel(x0, y0 + 1).0;
        let p11 = rgb.get_pixel(x0 + 1, y0 + 1).0;
        let mut out = [0u8; 3];
        for c in 0..3 {
            let top = f32::from(p00[c]) * (1.0 - fx) + f32::from(p10[c]) * fx;
            let bot = f32::from(p01[c]) * (1.0 - fx) + f32::from(p11[c]) * fx;
            out[c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
        }
        Rgb(out)
    })
}

/// Step 1c: Trim dark scanner borders / excess empty margin while preserving a 2.5% archival safety margin.
fn crop_archival_margins(rgb: &RgbImage) -> RgbImage {
    let (w, h) = rgb.dimensions();
    if w < 64 || h < 64 {
        return rgb.clone();
    }
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut count = 0usize;

    // Sample interior content (ignoring 2px outer scanner edge noise)
    for y in 2..(h - 2) {
        for x in 2..(w - 2) {
            let p = rgb.get_pixel(x, y).0;
            let luma = 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
            let is_red = p[0] > 95 && p[0] > p[1].saturating_add(28) && p[0] > p[2].saturating_add(28);
            // Content pixel: darker ink OR rubricated red ink (not pure dark black scanner border < 18)
            if (luma > 18.0 && luma < 175.0) || is_red {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                count += 1;
            }
        }
    }
    if count < 80 || max_x <= min_x + 24 || max_y <= min_y + 24 {
        return rgb.clone();
    }
    let pad_x = ((w as f32) * 0.025).round().max(8.0) as u32;
    let pad_y = ((h as f32) * 0.025).round().max(8.0) as u32;
    let x0 = min_x.saturating_sub(pad_x);
    let y0 = min_y.saturating_sub(pad_y);
    let x1 = (max_x + pad_x).min(w);
    let y1 = (max_y + pad_y).min(h);
    let cw = x1.saturating_sub(x0);
    let ch = y1.saturating_sub(y0);
    // Only crop if we trim meaningful excess (>4% area) and keep >=45% of image
    if cw * ch < (w * h) * 96 / 100 && cw >= w * 45 / 100 && ch >= h * 45 / 100 {
        DynamicImage::ImageRgb8(rgb.clone())
            .crop_imm(x0, y0, cw, ch)
            .to_rgb8()
    } else {
        rgb.clone()
    }
}

/// Step 2: O(1) integral-image large-kernel background division (flattens shadows, stains & yellowing).
fn jawi_flatten_illumination(rgb: &RgbImage) -> RgbImage {
    let (w, h) = rgb.dimensions();
    let wi = w as usize;
    let hi = h as usize;
    let stride = wi + 1;
    let mut int_r = vec![0u64; (hi + 1) * stride];
    let mut int_g = vec![0u64; (hi + 1) * stride];
    let mut int_b = vec![0u64; (hi + 1) * stride];

    for y in 0..hi {
        let mut row_r = 0u64;
        let mut row_g = 0u64;
        let mut row_b = 0u64;
        for x in 0..wi {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            row_r += u64::from(p[0]);
            row_g += u64::from(p[1]);
            row_b += u64::from(p[2]);
            let cur = (y + 1) * stride + (x + 1);
            let up = y * stride + (x + 1);
            int_r[cur] = int_r[up] + row_r;
            int_g[cur] = int_g[up] + row_g;
            int_b[cur] = int_b[up] + row_b;
        }
    }

    let radius = (wi.min(hi) / 24).clamp(15, 65) as isize;
    let box_mean = |integ: &[u64], x: isize, y: isize| -> f32 {
        let x0 = (x - radius).max(0) as usize;
        let y0 = (y - radius).max(0) as usize;
        let x1 = (x + radius + 1).min(wi as isize) as usize;
        let y1 = (y + radius + 1).min(hi as isize) as usize;
        let area = ((x1 - x0) * (y1 - y0)).max(1) as f32;
        let sum = integ[y1 * stride + x1] + integ[y0 * stride + x0]
            - integ[y0 * stride + x1]
            - integ[y1 * stride + x0];
        (sum as f32) / area
    };

    // Warm archival ivory paper target (248, 245, 238) removes yellow cast cleanly without harsh clinical clipping
    ImageBuffer::from_fn(w, h, |x, y| {
        let p = rgb.get_pixel(x, y).0;
        let xi = x as isize;
        let yi = y as isize;
        let br = box_mean(&int_r, xi, yi).max(32.0);
        let bg = box_mean(&int_g, xi, yi).max(32.0);
        let bb = box_mean(&int_b, xi, yi).max(32.0);
        let nr = (f32::from(p[0]) / br * 248.0).clamp(0.0, 255.0);
        let ng = (f32::from(p[1]) / bg * 245.0).clamp(0.0, 255.0);
        let nb = (f32::from(p[2]) / bb * 238.0).clamp(0.0, 255.0);
        Rgb([nr.round() as u8, ng.round() as u8, nb.round() as u8])
    })
}

/// Step 3: Isolate Jawi red-ink rubrication mask (headings, vocalization, punctuation).
fn detect_jawi_red_ink_mask(rgb: &RgbImage) -> Vec<bool> {
    let (w, h) = rgb.dimensions();
    let mut mask = vec![false; (w as usize) * (h as usize)];
    for y in 0..h {
        for x in 0..w {
            let p = rgb.get_pixel(x, y).0;
            let r = f32::from(p[0]);
            let g = f32::from(p[1]);
            let b = f32::from(p[2]);
            let min_gb = g.min(b);
            if r > 90.0 && (r - g) > 26.0 && (r - b) > 26.0 && (r - min_gb) / r.max(1.0) > 0.24 {
                mask[(y as usize) * (w as usize) + (x as usize)] = true;
            }
        }
    }
    mask
}

/// Step 4: Fast Native Rust 3x3 edge-preserving bilateral filter (removes paper grain without blurring *titik*).
fn bilateral_filter_3x3(rgb: &RgbImage) -> RgbImage {
    let (w, h) = rgb.dimensions();
    if w < 3 || h < 3 {
        return rgb.clone();
    }
    let sigma_r_sq = 24.0f32 * 24.0f32 * 2.0;
    let spatial = [0.6f32, 0.85, 0.6, 0.85, 1.0, 0.85, 0.6, 0.85, 0.6];
    let mut out = rgb.clone();
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let c = rgb.get_pixel(x, y).0;
            let cr = f32::from(c[0]);
            let cg = f32::from(c[1]);
            let cb = f32::from(c[2]);
            let (mut sr, mut sg, mut sb, mut sw) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let mut k = 0usize;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let n = rgb.get_pixel((x as i32 + dx) as u32, (y as i32 + dy) as u32).0;
                    let dr = f32::from(n[0]) - cr;
                    let dg = f32::from(n[1]) - cg;
                    let db = f32::from(n[2]) - cb;
                    let dist_sq = (dr * dr + dg * dg + db * db) / 3.0;
                    let w_val = spatial[k] * (-dist_sq / sigma_r_sq).exp();
                    sr += f32::from(n[0]) * w_val;
                    sg += f32::from(n[1]) * w_val;
                    sb += f32::from(n[2]) * w_val;
                    sw += w_val;
                    k += 1;
                }
            }
            if sw > 0.0 {
                out.put_pixel(
                    x,
                    y,
                    Rgb([
                        (sr / sw).round().clamp(0.0, 255.0) as u8,
                        (sg / sw).round().clamp(0.0, 255.0) as u8,
                        (sb / sw).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
    out
}

/// Step 5b: O(1) Integral-Image Sauvola Adaptive Binarization + red-ink foreground preservation
/// + titik-safe 1px isolated dust removal (strictly protects 2x2 / 3x3 single-dot *titik*).
fn jawi_sauvola_binarize_preserve_titik(rgb: &RgbImage, red_mask: &[bool]) -> RgbImage {
    let (w, h) = rgb.dimensions();
    let wi = w as usize;
    let hi = h as usize;
    let stride = wi + 1;
    let mut int_sum = vec![0.0f64; (hi + 1) * stride];
    let mut int_sq = vec![0.0f64; (hi + 1) * stride];
    let mut gray = vec![0u8; wi * hi];

    for y in 0..hi {
        let mut r_sum = 0.0f64;
        let mut r_sq = 0.0f64;
        for x in 0..wi {
            let p = rgb.get_pixel(x as u32, y as u32).0;
            let l = (0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]))
                .round()
                .clamp(0.0, 255.0);
            gray[y * wi + x] = l as u8;
            r_sum += l;
            r_sq += l * l;
            let cur = (y + 1) * stride + (x + 1);
            let up = y * stride + (x + 1);
            int_sum[cur] = int_sum[up] + r_sum;
            int_sq[cur] = int_sq[up] + r_sq;
        }
    }

    let rad = ((wi.min(hi) / 36).clamp(7, 20)) as isize;
    let k_val = 0.22f64;
    let mut fg = vec![false; wi * hi];

    for y in 0..hi {
        let y0 = (y as isize - rad).max(0) as usize;
        let y1 = (y as isize + rad + 1).min(hi as isize) as usize;
        for x in 0..wi {
            let idx = y * wi + x;
            if red_mask.get(idx).copied().unwrap_or(false) {
                fg[idx] = true;
                continue;
            }
            let x0 = (x as isize - rad).max(0) as usize;
            let x1 = (x as isize + rad + 1).min(wi as isize) as usize;
            let area = ((x1 - x0) * (y1 - y0)).max(1) as f64;
            let s1 = int_sum[y1 * stride + x1] + int_sum[y0 * stride + x0]
                - int_sum[y0 * stride + x1]
                - int_sum[y1 * stride + x0];
            let s2 = int_sq[y1 * stride + x1] + int_sq[y0 * stride + x0]
                - int_sq[y0 * stride + x1]
                - int_sq[y1 * stride + x0];
            let mean = s1 / area;
            let var = (s2 / area - mean * mean).max(0.0);
            let std = var.sqrt();
            let thresh = mean * (1.0 + k_val * (std / 128.0 - 1.0));
            fg[idx] = f64::from(gray[idx]) < thresh;
        }
    }

    // Fix 6.5: Stroke-aware speckle removal (< 3 px connected components ONLY if > 10 px away from any stroke).
    // Any dot within 10 px of a letter stroke is 100% preserved so single-dot Jawi *titik* are never deleted.
    let mut clean_fg = fg.clone();
    if wi >= 3 && hi >= 3 {
        let mut visited = vec![false; wi * hi];
        let mut comp_is_tiny = vec![false; wi * hi];
        let mut tiny_comps: Vec<Vec<(usize, usize)>> = Vec::new();
        for y in 0..hi {
            for x in 0..wi {
                let idx = y * wi + x;
                if !fg[idx] || visited[idx] {
                    continue;
                }
                let mut stack = vec![(x, y)];
                let mut pixels: Vec<(usize, usize)> = Vec::new();
                visited[idx] = true;
                while let Some((cx, cy)) = stack.pop() {
                    pixels.push((cx, cy));
                    for dy in -1isize..=1 {
                        for dx in -1isize..=1 {
                            if dx == 0 && dy == 0 {
                                continue;
                            }
                            let nx = cx as isize + dx;
                            let ny = cy as isize + dy;
                            if nx >= 0 && ny >= 0 && (nx as usize) < wi && (ny as usize) < hi {
                                let nidx = (ny as usize) * wi + (nx as usize);
                                if fg[nidx] && !visited[nidx] {
                                    visited[nidx] = true;
                                    stack.push((nx as usize, ny as usize));
                                }
                            }
                        }
                    }
                }
                if pixels.len() < 3 {
                    for &(px, py) in &pixels {
                        comp_is_tiny[py * wi + px] = true;
                    }
                    tiny_comps.push(pixels);
                }
            }
        }
        // Only remove a < 3px speck if NO non-tiny stroke pixel lies within 10 px radius
        for comp in tiny_comps {
            let mut near_stroke = false;
            'outer: for &(px, py) in &comp {
                let y0 = py.saturating_sub(10);
                let y1 = (py + 10).min(hi - 1);
                let x0 = px.saturating_sub(10);
                let x1 = (px + 10).min(wi - 1);
                for sy in y0..=y1 {
                    let row = sy * wi;
                    for sx in x0..=x1 {
                        let sidx = row + sx;
                        if fg[sidx] && !comp_is_tiny[sidx] {
                            near_stroke = true;
                            break 'outer;
                        }
                    }
                }
            }
            if !near_stroke {
                for &(px, py) in &comp {
                    clean_fg[py * wi + px] = false;
                }
            }
        }
    }

    ImageBuffer::from_fn(w, h, |x, y| {
        if clean_fg[(y as usize) * wi + (x as usize)] {
            Rgb([14, 14, 14])
        } else {
            Rgb([255, 255, 255])
        }
    })
}

fn run_jawi_manuscript_pipeline(cfg: &AppConfig, orig: &DynamicImage) -> JawiPipelineOutput {
    let mut stages: Vec<String> = Vec::new();
    let mut steps: Vec<&'static str> = Vec::new();

    // Step 1: Deskew & Archival Margin Cropping
    let mut rgb = orig.to_rgb8();
    let skew_deg = estimate_jawi_skew_deg(&rgb);
    if skew_deg.abs() >= 0.5 {
        let p0 = *rgb.get_pixel(rgb.width() / 2, 2.min(rgb.height() - 1));
        rgb = rotate_rgb_bilinear(&rgb, skew_deg, p0);
        steps.push("jawi_projection_deskew");
        stages.push(format!("Step 1 · Deskew ({skew_deg:+.1}°) & Margin Crop"));
    } else {
        stages.push("Step 1 · Skew < 0.5° (straight) & Margin Crop".to_string());
    }
    rgb = crop_archival_margins(&rgb);
    steps.push("archival_margin_crop");

    // Step 2: Illumination Flattening & De-Yellowing (Large-Kernel Background Division)
    let flattened = jawi_flatten_illumination(&rgb);
    steps.push("illumination_flattening_background_division");
    stages.push("Step 2 · Illumination Flattening & De-Yellowing (Background Division)".to_string());

    // Step 3: Rubrication (Red Ink) Separation
    let red_mask = detect_jawi_red_ink_mask(&flattened);
    let red_count = red_mask.iter().filter(|&&b| b).count();
    steps.push("rubrication_red_ink_separation");
    stages.push(format!(
        "Step 3 · Rubrication Red-Ink Mask ({red_count} px isolated)"
    ));

    // Step 4: Edge-Preserving Denoising (NAFNet-SIDD ONNX if present, else Fast Bilateral Filter)
    let (denoised_rgb, denoise_label) = if let Some(nafnet_path) = find_nafnet_onnx_model(cfg)
        && let Ok((img, lbl)) = run_restormer_onnx_deblur(cfg, &nafnet_path, &DynamicImage::ImageRgb8(flattened.clone()))
    {
        steps.push("nafnet_sidd_onnx_denoise");
        (img.to_rgb8(), lbl)
    } else {
        steps.push("edge_preserving_bilateral_denoise");
        (bilateral_filter_3x3(&flattened), "Fast Bilateral Filter".to_string())
    };
    stages.push(format!("Step 4 · Edge-Preserving Denoise ({denoise_label})"));

    // Step 5a: Visual Archival Copy (clean color-restored + boosted red rubrication + crisp black ink)
    let mut visual = autocontrast_rgb(&denoised_rgb, 1.0);
    visual = unsharp_mask_rgb(&visual, 0.75);
    let (vw, vh) = visual.dimensions();
    if red_count > 0 && red_mask.len() == (vw as usize) * (vh as usize) {
        for y in 0..vh {
            for x in 0..vw {
                let idx = (y as usize) * (vw as usize) + (x as usize);
                if red_mask[idx] {
                    let p = visual.get_pixel(x, y).0;
                    // Enhance crimson clarity for human readers without losing natural parchment look
                    let nr = (f32::from(p[0]) * 1.12).min(215.0) as u8;
                    let ng = (f32::from(p[1]) * 0.78) as u8;
                    let nb = (f32::from(p[2]) * 0.78) as u8;
                    visual.put_pixel(x, y, Rgb([nr, ng, nb]));
                }
            }
        }
    }
    steps.push("visual_archival_color_restoration");

    // Step 5b: HTR/OCR Copy (Sauvola Adaptive Binarization + red-ink foreground + titik-safe 1px dust removal)
    let ocr_ready = jawi_sauvola_binarize_preserve_titik(&denoised_rgb, &red_mask);
    steps.push("sauvola_htr_ocr_binarization_titik_safe");
    stages.push(
        "Step 5 · Dual Output (Visual Archival Copy + Titik-Safe Sauvola HTR/OCR Copy)".to_string(),
    );

    JawiPipelineOutput {
        visual_archival_copy: DynamicImage::ImageRgb8(visual),
        ocr_ready_copy: DynamicImage::ImageRgb8(ocr_ready),
        signboard_roi_copy: None,
        engine_label: format!("Jawi 5-Step Pipeline ({denoise_label} + Sauvola Dual Output)"),
        stages,
        steps,
    }
}

fn white_balance_deyellow(img: &RgbImage, strength: f64) -> RgbImage {
    let (w, h) = img.dimensions();
    let total = ((w as usize) * (h as usize)).max(1) as f64;
    let (mut sr, mut sg, mut sb) = (0.0, 0.0, 0.0);
    for p in img.pixels() {
        sr += f64::from(p[0]);
        sg += f64::from(p[1]);
        sb += f64::from(p[2]);
    }
    let mr = (sr / total).max(1.0);
    let mg = (sg / total).max(1.0);
    let mb = (sb / total).max(1.0);
    let gray = (mr + mg + mb) / 3.0;
    let gr = 1.0 + ((gray / mr) - 1.0) * strength;
    let gg = 1.0 + ((gray / mg) - 1.0) * strength;
    let gb = 1.0 + ((gray / mb) - 1.0) * strength;

    ImageBuffer::from_fn(w, h, |x, y| {
        let p = img.get_pixel(x, y);
        Rgb([
            (f64::from(p[0]) * gr).round().clamp(0.0, 255.0) as u8,
            (f64::from(p[1]) * gg).round().clamp(0.0, 255.0) as u8,
            (f64::from(p[2]) * gb).round().clamp(0.0, 255.0) as u8,
        ])
    })
}

fn apply_gamma(img: &RgbImage, gamma: f64) -> RgbImage {
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = (((i as f64) / 255.0).powf(gamma) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    let (w, h) = img.dimensions();
    ImageBuffer::from_fn(w, h, |x, y| {
        let p = img.get_pixel(x, y);
        Rgb([lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]])
    })
}

fn autocontrast_rgb(img: &RgbImage, cutoff_pct: f32) -> RgbImage {
    let (w, h) = img.dimensions();
    let total = (w as usize) * (h as usize);
    if total == 0 {
        return img.clone();
    }
    let cut = ((total as f32) * (cutoff_pct / 100.0)) as usize;
    let mut lut = [[0u8; 256]; 3];
    for ch in 0..3 {
        let mut hist = [0usize; 256];
        for p in img.pixels() {
            hist[p[ch] as usize] += 1;
        }
        let mut lo = 0usize;
        let mut acc = 0usize;
        while lo < 255 && acc + hist[lo] <= cut {
            acc += hist[lo];
            lo += 1;
        }
        let mut hi = 255usize;
        acc = 0;
        while hi > lo && acc + hist[hi] <= cut {
            acc += hist[hi];
            hi -= 1;
        }
        let span = hi.saturating_sub(lo);
        if span == 0 {
            for (i, slot) in lut[ch].iter_mut().enumerate() {
                *slot = i as u8;
            }
        } else {
            for (i, slot) in lut[ch].iter_mut().enumerate() {
                let scaled = if i <= lo {
                    0.0
                } else if i >= hi {
                    255.0
                } else {
                    ((i - lo) as f32) * 255.0 / (span as f32)
                };
                *slot = scaled.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    ImageBuffer::from_fn(w, h, |x, y| {
        let p = img.get_pixel(x, y);
        Rgb([
            lut[0][p[0] as usize],
            lut[1][p[1] as usize],
            lut[2][p[2] as usize],
        ])
    })
}

fn unsharp_mask_rgb(img: &RgbImage, amount: f32) -> RgbImage {
    let (w, h) = img.dimensions();
    if w < 3 || h < 3 {
        return img.clone();
    }
    ImageBuffer::from_fn(w, h, |x, y| {
        if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
            return *img.get_pixel(x, y);
        }
        let c = img.get_pixel(x, y);
        let l = img.get_pixel(x - 1, y);
        let r = img.get_pixel(x + 1, y);
        let u = img.get_pixel(x, y - 1);
        let d = img.get_pixel(x, y + 1);
        let mut out = [0u8; 3];
        for ch in 0..3 {
            let blur =
                (f32::from(l[ch]) + f32::from(r[ch]) + f32::from(u[ch]) + f32::from(d[ch])) * 0.25;
            let val = f32::from(c[ch]) + (f32::from(c[ch]) - blur) * (amount - 1.0);
            out[ch] = val.round().clamp(0.0, 255.0) as u8;
        }
        Rgb(out)
    })
}

/// Stage 1 Domain Gate (< 5 ms): Distinguishes natural outdoor/scene photos (road signs, shopfronts,
/// monuments, people) from flat scanned archival manuscripts/parchments so manuscript illumination
/// division & Sauvola binarization are NEVER applied to natural photos.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ImageDomainReport {
    pub is_natural_scene: bool,
    pub high_saturation_pct: f64,
    pub outdoor_chroma_pct: f64,
    pub rationale: String,
}

pub fn classify_image_domain(rgb: &RgbImage) -> ImageDomainReport {
    let (w, h) = rgb.dimensions();
    let step_x = (w / 160).max(1);
    let step_y = (h / 160).max(1);
    let mut total = 0u64;
    let mut high_sat = 0u64;
    let mut outdoor_chroma = 0u64;

    let mut y = 0u32;
    while y < h {
        let mut x = 0u32;
        while x < w {
            let [r, g, b] = rgb.get_pixel(x, y).0;
            let rf = f64::from(r) / 255.0;
            let gf = f64::from(g) / 255.0;
            let bf = f64::from(b) / 255.0;
            let max_c = rf.max(gf).max(bf);
            let min_c = rf.min(gf).min(bf);
            let delta = max_c - min_c;
            let sat = if max_c > 1e-6 { delta / max_c } else { 0.0 };
            let hue = if delta < 1e-6 {
                0.0
            } else if (max_c - rf).abs() < 1e-6 {
                60.0 * (((gf - bf) / delta).rem_euclid(6.0))
            } else if (max_c - gf).abs() < 1e-6 {
                60.0 * (((bf - rf) / delta) + 2.0)
            } else {
                60.0 * (((rf - gf) / delta) + 4.0)
            };

            total += 1;
            if sat > 0.28 && max_c > 0.18 {
                high_sat += 1;
                // Foliage greens (65..165 deg) or road-sign/sky blues (190..260 deg)
                if (65.0..=165.0).contains(&hue) || (190.0..=260.0).contains(&hue) {
                    outdoor_chroma += 1;
                }
            }
            x += step_x;
        }
        y += step_y;
    }

    let high_sat_pct = high_sat as f64 / total.max(1) as f64;
    let outdoor_pct = outdoor_chroma as f64 / total.max(1) as f64;
    let is_natural_scene = high_sat_pct >= 0.14 || outdoor_pct >= 0.08;
    let rationale = if is_natural_scene {
        format!(
            "Natural scene photo detected (high_sat={:.1}%, outdoor_green_blue={:.1}%) — diverted from manuscript background division",
            high_sat_pct * 100.0,
            outdoor_pct * 100.0
        )
    } else {
        format!(
            "Scanned paper/parchment histogram detected (high_sat={:.1}%, outdoor_green_blue={:.1}%) — routed to archival manuscript pipeline",
            high_sat_pct * 100.0,
            outdoor_pct * 100.0
        )
    };

    ImageDomainReport {
        is_natural_scene,
        high_saturation_pct: (high_sat_pct * 1000.0).round() / 10.0,
        outdoor_chroma_pct: (outdoor_pct * 1000.0).round() / 10.0,
        rationale,
    }
}

/// Detects a high-chroma Malaysian signboard ROI (blue/green/dark sign panel) with +10% margin padding.
pub fn detect_signboard_roi(rgb: &RgbImage) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = rgb.dimensions();
    if w < 32 || h < 32 {
        return None;
    }
    let step = (w.max(h) / 240).max(1);
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut hits = 0u64;

    let mut y = 0u32;
    while y < h {
        let mut x = 0u32;
        while x < w {
            let [r, g, b] = rgb.get_pixel(x, y).0;
            // Malaysian road/public signage: deep blue (b > r+25 && b > g+12) or highway green (g > r+20 && g > b+15 && g < 165)
            let is_sign_blue = b > r.saturating_add(25) && b > g.saturating_add(12) && b > 70;
            let is_sign_green =
                g > r.saturating_add(22) && g > b.saturating_add(15) && g > 55 && g < 150 && r < 95;
            if is_sign_blue || is_sign_green {
                hits += 1;
                if x < min_x {
                    min_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
            }
            x += step;
        }
        y += step;
    }

    let sampled = ((w / step).max(1) as u64) * ((h / step).max(1) as u64);
    let ratio = hits as f64 / sampled.max(1) as f64;
    if ratio < 0.015 || max_x <= min_x + 16 || max_y <= min_y + 12 {
        return None;
    }
    let bw = max_x - min_x;
    let bh = max_y - min_y;
    let pad_x = (bw as f64 * 0.08).round() as u32;
    let pad_y = (bh as f64 * 0.10).round() as u32;
    let x0 = min_x.saturating_sub(pad_x);
    let y0 = min_y.saturating_sub(pad_y);
    let x1 = (max_x + pad_x).min(w - 1);
    let y1 = (max_y + pad_y).min(h - 1);
    Some((x0, y0, x1, y1))
}

/// Checks if a signboard crop has light/white lettering on a dark background (`mean_fg > mean_bg`).
pub fn is_light_on_dark_crop(crop: &RgbImage) -> bool {
    let mut sum_luma = 0u64;
    let mut bright_px = 0u64;
    let total = (crop.width() as u64 * crop.height() as u64).max(1);
    for px in crop.pixels() {
        let [r, g, b] = px.0;
        let lum = (r as u64 * 299 + g as u64 * 587 + b as u64 * 114) / 1000;
        sum_luma += lum;
        if lum >= 185 {
            bright_px += 1;
        }
    }
    let mean_luma = sum_luma as f64 / total as f64;
    let bright_ratio = bright_px as f64 / total as f64;
    mean_luma < 145.0 && bright_ratio >= 0.03 && bright_ratio <= 0.45
}

fn invert_rgb_image(crop: &RgbImage) -> RgbImage {
    let mut out = crop.clone();
    for px in out.pixels_mut() {
        px.0 = [255 - px.0[0], 255 - px.0[1], 255 - px.0[2]];
    }
    out
}

/// Scene-Text Signage Pipeline (triggered when Domain Gate detects a natural outdoor photo):
/// - Keeps full photo natural (gentle clarity only, NEVER runs manuscript background division!)
/// - Detects signboard ROI (+10% pad), applies mild local contrast inside ROI
/// - Checks light-on-dark polarity (e.g., white Jawi/Rumi on blue Malaysian road sign) and inverts
///   ONLY the OCR crop so PaddleOCR sees dark ink on light background.
fn run_scene_text_signage_pipeline(
    orig: &DynamicImage,
    domain: &ImageDomainReport,
) -> JawiPipelineOutput {
    let rgb = orig.to_rgb8();
    let mut stages = vec![format!("Gate · {}", domain.rationale)];
    let mut steps = vec!["scene_text_domain_gate"];

    // Gentle full-frame clarity (preserves sky, foliage, and faces naturally)
    let mut visual = unsharp_mask_rgb(&rgb, 0.35);
    steps.push("gentle_global_clarity");

    let mut signboard_roi_copy: Option<DynamicImage> = None;
    let ocr_ready_copy = if let Some((x0, y0, x1, y1)) = detect_signboard_roi(&rgb) {
        let cw = (x1 - x0 + 1).max(1);
        let ch = (y1 - y0 + 1).max(1);
        let roi_crop = image::imageops::crop_imm(&rgb, x0, y0, cw, ch).to_image();
        let roi_sharp = unsharp_mask_rgb(&roi_crop, 0.85);
        signboard_roi_copy = Some(DynamicImage::ImageRgb8(roi_sharp.clone()));
        // Blend enhanced signboard ROI back into visual photo
        for dy in 0..ch {
            for dx in 0..cw {
                visual.put_pixel(x0 + dx, y0 + dy, *roi_sharp.get_pixel(dx, dy));
            }
        }
        steps.push("signboard_roi_crop_enhance");
        stages.push(format!(
            "Signboard ROI · Detected [{x0},{y0} -> {x1},{y1}] (+10% pad) & enhanced locally"
        ));

        if is_light_on_dark_crop(&roi_sharp) {
            steps.push("signboard_polarity_invert_ocr");
            stages.push(
                "Polarity Check · White-on-Dark signage detected -> inverted (-negate) OCR crop generated"
                    .to_string(),
            );
            DynamicImage::ImageRgb8(invert_rgb_image(&roi_sharp))
        } else {
            stages.push("Polarity Check · Dark-on-Light signage -> clean ROI OCR crop generated".to_string());
            DynamicImage::ImageRgb8(roi_sharp)
        }
    } else {
        stages.push("Scene Photo · Applied gentle natural clarity without manuscript binarization".to_string());
        DynamicImage::ImageRgb8(visual.clone())
    };

    JawiPipelineOutput {
        visual_archival_copy: DynamicImage::ImageRgb8(visual),
        ocr_ready_copy,
        signboard_roi_copy,
        engine_label: "Scene-Text Signage Pipeline (Domain Gate + ROI Crop + Polarity-Safe OCR)"
            .to_string(),
        stages,
        steps,
    }
}

// ─── Portrait Face Restoration Pipeline (YuNet + Real-ESRGAN + CodeFormer) ───

struct FaceRestoreOutput {
    restored_image: DynamicImage,
    engine_label: String,
    stages: Vec<String>,
    steps: Vec<&'static str>,
    scale_factor: u32,
    faces_restored: usize,
    fidelity_weight: f64,
}

fn find_codeformer_onnx_model(cfg: &AppConfig) -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("CODEFORMER_ONNX_PATH") {
        let p = PathBuf::from(env_p.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let models_dir = cfg.project_root.join("models");
    for name in ["codeformer.onnx", "codeformer_fp16.onnx", "gfpgan_v1.4.onnx"] {
        let p = models_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Runs neural CodeFormer (`512x512`, `[-1, 1]` normalization, fidelity weight `w` in `0.50..=0.95`)
/// on a single aligned face crop via ONNX Runtime (`ort`).
fn run_codeformer_onnx_face(
    cfg: &AppConfig,
    model_path: &Path,
    face_rgb: &RgbImage,
    fidelity_w: f64,
) -> Result<RgbImage, String> {
    let env = ort::init_from(&cfg.ort_dylib_path)
        .map_err(|e| format!("ORT init error: {e}"))?
        .build()
        .map_err(|e| format!("ORT env build error: {e}"))?;
    let mut sess = Session::builder(&env)
        .map_err(|e| format!("ORT CodeFormer builder error: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| format!("ORT CodeFormer opt error: {e}"))?
        .with_intra_threads(4)
        .map_err(|e| format!("ORT CodeFormer threads error: {e}"))?
        .commit_from_file(model_path)
        .map_err(|e| format!("ORT CodeFormer load error: {e}"))?;

    let (orig_w, orig_h) = face_rgb.dimensions();
    let resized = image::imageops::resize(face_rgb, 512, 512, FilterType::Lanczos3);
    let side = 512usize;
    let plane = side * side;
    let mut data = vec![0.0f32; 3 * plane];
    for y in 0..side {
        for x in 0..side {
            let p = resized.get_pixel(x as u32, y as u32).0;
            let idx = y * side + x;
            data[idx] = (f32::from(p[0]) / 255.0 - 0.5) / 0.5;
            data[plane + idx] = (f32::from(p[1]) / 255.0 - 0.5) / 0.5;
            data[2 * plane + idx] = (f32::from(p[2]) / 255.0 - 0.5) / 0.5;
        }
    }

    let in0_name = sess
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "input".to_string());
    let in1_name = sess.inputs().get(1).map(|i| i.name().to_string());
    let img_tensor = Tensor::from_array(([1usize, 3, side, side], data))
        .map_err(|e| format!("CodeFormer tensor error: {e}"))?;

    let outputs = if let Some(w_name) = in1_name {
        let w_tensor = Tensor::from_array(([1usize], vec![fidelity_w]))
            .map_err(|e| format!("CodeFormer w tensor error: {e}"))?;
        sess.run(ort::inputs![in0_name.as_str() => img_tensor, w_name.as_str() => w_tensor])
            .map_err(|e| format!("CodeFormer run error: {e}"))?
    } else {
        sess.run(ort::inputs![in0_name.as_str() => img_tensor])
            .map_err(|e| format!("CodeFormer run error: {e}"))?
    };

    let (shape, out_slice) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("CodeFormer extract error: {e}"))?;
    if shape.len() != 4 {
        return Err("Unexpected CodeFormer ONNX output shape".to_string());
    }
    let oh = shape[2] as usize;
    let ow = shape[3] as usize;
    let oplane = oh * ow;
    let mut out_img = RgbImage::new(ow as u32, oh as u32);
    for y in 0..oh {
        for x in 0..ow {
            let idx = y * ow + x;
            let r = ((out_slice[idx] * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = ((out_slice[oplane + idx] * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            let b =
                ((out_slice[2 * oplane + idx] * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            out_img.put_pixel(x as u32, y as u32, Rgb([r, g, b]));
        }
    }
    if ow as u32 == orig_w && oh as u32 == orig_h {
        Ok(out_img)
    } else {
        Ok(image::imageops::resize(
            &out_img,
            orig_w,
            orig_h,
            FilterType::Lanczos3,
        ))
    }
}

/// Colour-matched feathered elliptical alpha paste-back (zero hard box seams).
pub fn paste_face_feathered_blend(bg: &mut RgbImage, restored_face: &RgbImage, x0: u32, y0: u32) {
    let (bg_w, bg_h) = bg.dimensions();
    let (fw, fh) = restored_face.dimensions();
    if fw < 4 || fh < 4 || x0 >= bg_w || y0 >= bg_h {
        return;
    }
    let eff_w = fw.min(bg_w - x0);
    let eff_h = fh.min(bg_h - y0);

    // Subtle 30% per-channel mean colour match toward the background skin tone
    let (mut bg_sum, mut fg_sum) = ([0.0f64; 3], [0.0f64; 3]);
    let mut cnt = 0.0f64;
    for dy in 0..eff_h {
        for dx in 0..eff_w {
            let bp = bg.get_pixel(x0 + dx, y0 + dy).0;
            let fp = restored_face.get_pixel(dx, dy).0;
            for c in 0..3 {
                bg_sum[c] += f64::from(bp[c]);
                fg_sum[c] += f64::from(fp[c]);
            }
            cnt += 1.0;
        }
    }
    let mut shift = [0.0f64; 3];
    if cnt > 0.0 {
        for c in 0..3 {
            shift[c] = ((bg_sum[c] / cnt) - (fg_sum[c] / cnt)) * 0.30;
        }
    }

    let cx = f64::from(eff_w) * 0.5;
    let cy = f64::from(eff_h) * 0.5;
    let rx = cx.max(1.0);
    let ry = cy.max(1.0);

    for dy in 0..eff_h {
        for dx in 0..eff_w {
            let nx = (f64::from(dx) - cx) / rx;
            let ny = (f64::from(dy) - cy) / ry;
            let dist = (nx * nx + ny * ny).sqrt();
            if dist >= 1.0 {
                continue;
            }
            let alpha = if dist <= 0.68 {
                1.0
            } else {
                let t = ((dist - 0.68) / 0.32).clamp(0.0, 1.0);
                0.5 * (1.0 + (std::f64::consts::PI * t).cos())
            };
            let bp = bg.get_pixel(x0 + dx, y0 + dy).0;
            let fp = restored_face.get_pixel(dx, dy).0;
            let mut out = [0u8; 3];
            for c in 0..3 {
                let adj_fg = (f64::from(fp[c]) + shift[c]).clamp(0.0, 255.0);
                let v = adj_fg * alpha + f64::from(bp[c]) * (1.0 - alpha);
                out[c] = v.round().clamp(0.0, 255.0) as u8;
            }
            bg.put_pixel(x0 + dx, y0 + dy, Rgb(out));
        }
    }
}

/// 5-Step Portrait Face Restoration Pipeline:
/// 1. YuNet Multi-Face Gate (refuses to touch manuscripts/animals/non-face scenes)
/// 2. Background Super-Resolution (Real-ESRGAN 2x / 4x)
/// 3. Per-Face CodeFormer ONNX (512x512, archival identity-safe w=0.75) or portrait clarity fallback
/// 4. Colour-Matched Feathered Elliptical Paste-Back
/// 5. Visual-Only Archival Governance Notice
fn run_face_restore_pipeline(
    cfg: &AppConfig,
    orig: &DynamicImage,
    face_boxes: &[[i32; 4]],
) -> FaceRestoreOutput {
    // Archival identity-safe default fidelity weight w = 0.75 (higher w = stronger identity preservation)
    let fidelity_w: f64 = std::env::var("ARKIB_CODEFORMER_WEIGHT")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.75_f64)
        .clamp(0.50, 0.95);

    let mut stages: Vec<String> = Vec::new();
    let mut steps: Vec<&'static str> = Vec::new();

    // Step 1: Strict YuNet Face-Only Gate
    if face_boxes.is_empty() {
        stages.push(
            "Step 1 · YuNet Face Gate: 0 human faces detected — skipped CodeFormer (face-only guard)"
                .to_string(),
        );
        let gentle = unsharp_mask_rgb(&orig.to_rgb8(), 0.45);
        steps.push("face_gate_skipped_no_faces");
        return FaceRestoreOutput {
            restored_image: DynamicImage::ImageRgb8(gentle),
            engine_label: "Face-Only Gate (No Human Faces Detected — Gentle Clarity Only)".to_string(),
            stages,
            steps,
            scale_factor: 1,
            faces_restored: 0,
            fidelity_weight: fidelity_w,
        };
    }

    stages.push(format!(
        "Step 1 · YuNet Face Detection: {} human face(s) isolated",
        face_boxes.len()
    ));
    steps.push("yunet_multi_face_gate");

    // Step 2: Background Upscale (Real-ESRGAN 2x for normal portraits, 4x for small photos)
    let (orig_w, orig_h) = orig.dimensions();
    let target_scale = if orig_w.max(orig_h) < 700 { 4u32 } else { 2u32 };
    let bg_spec = UpscaleSpec {
        scale: target_scale,
        anime_model: false,
        force_deblur: false,
    };
    let (up_bg_dyn, bg_label, bg_steps) = run_hybrid_upscale(cfg, orig, bg_spec);
    let mut bg_rgb = up_bg_dyn.to_rgb8();
    let actual_scale = target_scale;
    steps.extend(bg_steps);
    stages.push(format!("Step 2 · Background Upscale ({bg_label} {target_scale}×)"));

    let (bg_w, bg_h) = bg_rgb.dimensions();
    let sx = f64::from(bg_w) / f64::from(orig_w.max(1));
    let sy = f64::from(bg_h) / f64::from(orig_h.max(1));

    // Step 3 & 4: Per-Face CodeFormer ONNX (or Portrait Clarity Fallback) + Feathered Paste-Back
    let cf_model = find_codeformer_onnx_model(cfg);
    let mut restored_via_onnx = 0usize;
    let mut restored_total = 0usize;

    for &[bx, by, bw, bh] in face_boxes {
        if bw < 16 || bh < 16 {
            continue;
        }
        // Expand face box by +35% for hair/chin context on the upscaled canvas
        let pad_x = (f64::from(bw) * 0.35 * sx).round() as i64;
        let pad_y = (f64::from(bh) * 0.35 * sy).round() as i64;
        let x0 = ((f64::from(bx) * sx).round() as i64 - pad_x).clamp(0, (bg_w - 1) as i64) as u32;
        let y0 = ((f64::from(by) * sy).round() as i64 - pad_y).clamp(0, (bg_h - 1) as i64) as u32;
        let x1 = (((f64::from(bx + bw) * sx).round() as i64) + pad_x)
            .clamp(i64::from(x0 + 1), i64::from(bg_w)) as u32;
        let y1 = (((f64::from(by + bh) * sy).round() as i64) + pad_y)
            .clamp(i64::from(y0 + 1), i64::from(bg_h)) as u32;
        let cw = (x1 - x0).max(1);
        let ch = (y1 - y0).max(1);
        if cw < 24 || ch < 24 {
            continue;
        }

        let face_crop = image::imageops::crop_imm(&bg_rgb, x0, y0, cw, ch).to_image();
        let restored_crop = if let Some(ref mp) = cf_model {
            match run_codeformer_onnx_face(cfg, mp, &face_crop, fidelity_w) {
                Ok(cf_out) => {
                    restored_via_onnx += 1;
                    cf_out
                }
                Err(_) => {
                    let den = bilateral_filter_3x3(&face_crop);
                    unsharp_mask_rgb(&den, 0.55)
                }
            }
        } else {
            let den = bilateral_filter_3x3(&face_crop);
            unsharp_mask_rgb(&den, 0.55)
        };

        paste_face_feathered_blend(&mut bg_rgb, &restored_crop, x0, y0);
        restored_total += 1;
    }

    let engine_label = if restored_via_onnx > 0 {
        steps.push("codeformer_onnx_face_restore");
        steps.push("feathered_elliptical_paste_back");
        stages.push(format!(
            "Step 3 · CodeFormer ONNX (w={fidelity_w:.2}, identity-safe) restored {restored_via_onnx} face(s)"
        ));
        stages.push("Step 4 · Colour-Matched Feathered Elliptical Paste-Back".to_string());
        format!("YuNet + {bg_label} + CodeFormer ONNX (w={fidelity_w:.2})")
    } else {
        steps.push("portrait_bilateral_clarity_fallback");
        steps.push("feathered_elliptical_paste_back");
        stages.push(format!(
            "Step 3 · Portrait Clarity Fallback on {restored_total} face(s) (drop models/codeformer.onnx to enable neural CodeFormer w={fidelity_w:.2})"
        ));
        stages.push("Step 4 · Colour-Matched Feathered Elliptical Paste-Back".to_string());
        format!("YuNet + {bg_label} + Portrait Clarity (CodeFormer ONNX Ready)")
    };

    FaceRestoreOutput {
        restored_image: DynamicImage::ImageRgb8(bg_rgb),
        engine_label,
        stages,
        steps,
        scale_factor: actual_scale,
        faces_restored: restored_total,
        fidelity_weight: fidelity_w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_face_restore_feathered_blend_and_gate() {
        let mut bg = RgbImage::from_pixel(120, 120, Rgb([100, 100, 100]));
        let patch = RgbImage::from_pixel(60, 60, Rgb([200, 180, 160]));
        paste_face_feathered_blend(&mut bg, &patch, 30, 30);
        // Center pixel should be strongly blended toward patch; outer corner stays untouched background
        let center = bg.get_pixel(60, 60).0;
        let corner = bg.get_pixel(30, 30).0;
        assert!(center[0] > 150, "Center of pasted face should reflect restored patch: {center:?}");
        assert_eq!(corner, [100, 100, 100], "Outer ellipse corner must remain untouched background");
    }

    #[test]
    fn test_scene_text_domain_gate_and_signboard_polarity() {
        // Synthetic Malaysian street sign photo: blue signboard with white lettering + green foliage
        let mut scene = RgbImage::from_pixel(240, 160, Rgb([210, 225, 240]));
        // Green foliage at bottom
        for y in 95..160 {
            for x in 0..240 {
                scene.put_pixel(x, y, Rgb([45, 130, 50]));
            }
        }
        // Blue Malaysian road signboard in upper half
        for y in 20..75 {
            for x in 20..190 {
                scene.put_pixel(x, y, Rgb([35, 65, 165]));
            }
        }
        // White lettering stripes inside signboard
        for y in 36..44 {
            for x in 45..165 {
                scene.put_pixel(x, y, Rgb([245, 245, 245]));
            }
        }
        let dom = classify_image_domain(&scene);
        assert!(dom.is_natural_scene, "Outdoor street photo must be detected as natural scene: {dom:?}");

        let roi = detect_signboard_roi(&scene).expect("Signboard ROI should be detected");
        let crop = image::imageops::crop_imm(&scene, roi.0, roi.1, roi.2 - roi.0 + 1, roi.3 - roi.1 + 1).to_image();
        assert!(is_light_on_dark_crop(&crop), "White lettering on dark blue sign must trigger polarity inversion");

        // Synthetic flat cream parchment manuscript (should NOT be flagged as natural scene)
        let paper = RgbImage::from_pixel(200, 200, Rgb([238, 228, 205]));
        let paper_dom = classify_image_domain(&paper);
        assert!(!paper_dom.is_natural_scene, "Flat parchment must route to archival manuscript pipeline");
    }

    #[test]
    fn test_damage_classification_synthetic() {
        // Yellowed, faded archival parchment simulation
        let aged = DynamicImage::ImageRgb8(RgbImage::from_pixel(400, 400, Rgb([210, 190, 140])));
        let s = compute_pixel_stats(&aged);
        assert!(s.aging_score > 0.40);
        assert!(s.faded_score > 0.60);
        assert_eq!(
            DamageLevel::from_score(s.faded_score, 0.28, 0.48, 0.68),
            DamageLevel::Heavy
        );
    }

    #[test]
    fn test_upscale_mode_parsing() {
        assert_eq!(
            parse_upscale_mode("ai_upscale_2x"),
            Some(UpscaleSpec {
                scale: 2,
                anime_model: false,
                force_deblur: false
            })
        );
        assert_eq!(
            parse_upscale_mode("ai_upscale_4x"),
            Some(UpscaleSpec {
                scale: 4,
                anime_model: false,
                force_deblur: false
            })
        );
        assert_eq!(
            parse_upscale_mode("ai_upscale_anime"),
            Some(UpscaleSpec {
                scale: 4,
                anime_model: true,
                force_deblur: false
            })
        );
        assert_eq!(parse_upscale_mode("auto"), None);
    }
}
