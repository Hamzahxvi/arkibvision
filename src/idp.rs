//! ArkibVision Intelligent Document Processing (IDP) Extensions (`src/idp.rs`)
//!
//! Completes the 10/10 archival Document AI stack alongside ATR, HWR, IWR, OCV, OLR, and Text-Line Extraction:
//! 1. **W3C hOCR 1.2 Export (`generate_hocr`)** — Standards-compliant HTML with line bounding boxes & confidences.
//! 2. **Malaysian Archival NER (`extract_archival_ner`)** — Deterministic `<1ms` extraction of `PERSON`, `ORG`,
//!    `LOCATION`, `DATE_MASIHI`, `DATE_HIJRI`, and archival `REF_CODE` entities.
//! 3. **Optical Mark Recognition (`detect_omr_marks`)** — Pure-Rust checkbox & selection-box detector
//!    (`checked` `[x]` vs `unchecked` `[ ]`) for scanned archival forms and registers.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

// ─── 1. W3C hOCR 1.2 Export ──────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HocrLine {
    pub text: String,
    pub bbox: [u32; 4], // [x0, y0, x1, y1]
    pub confidence: f32,
    pub is_rtl: bool,
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Generate a W3C hOCR 1.2 document from extracted lines, bounding boxes, and confidence scores.
pub fn generate_hocr(page_id: &str, width: u32, height: u32, lines: &[HocrLine]) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">\n");
    out.push_str("<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"ms\" lang=\"ms\">\n<head>\n");
    out.push_str("  <title>ArkibVision hOCR Export</title>\n");
    out.push_str("  <meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" />\n");
    out.push_str("  <meta name=\"ocr-system\" content=\"ArkibVision IDP (Kraken 7.3 + PaddleOCR)\" />\n");
    out.push_str("  <meta name=\"ocr-capabilities\" content=\"ocr_page ocr_carea ocr_par ocr_line ocrx_word\" />\n");
    out.push_str("</head>\n<body>\n");
    out.push_str(&format!(
        "  <div class=\"ocr_page\" id=\"page_{}\" title=\"bbox 0 0 {} {}\">\n",
        html_escape(page_id),
        width,
        height
    ));
    out.push_str(&format!(
        "    <div class=\"ocr_carea\" id=\"block_1\" title=\"bbox 0 0 {} {}\">\n      <p class=\"ocr_par\" id=\"par_1\">\n",
        width, height
    ));

    for (i, ln) in lines.iter().enumerate() {
        let [x0, y0, x1, y1] = ln.bbox;
        let conf_pct = (ln.confidence.clamp(0.0, 1.0) * 100.0).round() as u32;
        let dir_attr = if ln.is_rtl { " dir=\"rtl\"" } else { "" };
        out.push_str(&format!(
            "        <span class=\"ocr_line\" id=\"line_{}\"{} title=\"bbox {} {} {} {}; x_wconf {}\">{}</span>\n",
            i + 1,
            dir_attr,
            x0,
            y0,
            x1,
            y1,
            conf_pct,
            html_escape(&ln.text)
        ));
    }

    out.push_str("      </p>\n    </div>\n  </div>\n</body>\n</html>\n");
    out
}

// ─── 2. Malaysian Archival Named Entity Recognition (NER) ────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NerEntity {
    pub label: String, // PERSON | ORG | LOCATION | DATE_MASIHI | DATE_HIJRI | REF_CODE
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NerResult {
    pub total_entities: usize,
    pub entities: Vec<NerEntity>,
}

fn push_unique(
    out: &mut Vec<NerEntity>,
    seen: &mut HashSet<(String, String)>,
    label: &str,
    text: &str,
) {
    let mut cleaned_buf = text
        .trim()
        .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '"' | '\''))
        .trim_start_matches('(')
        .to_string();
    // Preserve balanced closing `)` when the entity contains an opening `(` (e.g. `Universiti Teknologi MARA (UiTM)`)
    if !cleaned_buf.contains('(') {
        cleaned_buf = cleaned_buf.trim_end_matches(')').to_string();
    }
    let cleaned = cleaned_buf.as_str();
    if cleaned.len() < 2 {
        return;
    }
    let key = (label.to_string(), cleaned.to_lowercase());
    if seen.insert(key) {
        out.push(NerEntity {
            label: label.to_string(),
            text: cleaned.to_string(),
        });
    }
}

fn is_title_word(w: &str) -> bool {
    let clean = w.trim_matches(|c: char| !c.is_alphabetic());
    let mut chars = clean.chars();
    matches!(chars.next(), Some(c) if c.is_uppercase()) && clean.len() >= 2
}

/// Returns true if a token ends with sentence- or clause-terminating punctuation,
/// preventing multi-word NER spans from crossing sentence boundaries (e.g. `arkib. Apa`).
fn ends_with_sentence_punct(tok: &str) -> bool {
    let t = tok.trim_end_matches(|c: char| matches!(c, '"' | '\'' | ')' | ']' | '”' | '’'));
    t.ends_with('.')
        || t.ends_with('?')
        || t.ends_with('!')
        || t.ends_with(';')
        || t.ends_with(':')
        || t.ends_with(',')
}

/// Returns true if a token is a known AI model name, ML framework, or technical standard
/// that must NOT be misclassified as an archival `REF_CODE` (e.g. `Qwen3-Embedding`).
fn is_excluded_ref_code(tok: &str) -> bool {
    let low = tok.to_ascii_lowercase();
    const MODEL_AND_TECH_DENYLIST: &[&str] = &[
        "qwen", "llama", "gpt-", "claude-", "gemini-", "mistral", "mixtral", "deepseek",
        "gemma", "phi-", "bge-", "nomic-", "whisper", "embedding", "embed", "rerank",
        "instruct", "codeformer", "realesrgan", "yunet", "mobilefacenet", "paddleocr",
        "kraken", "bert", "roberta", "deberta", "clip-", "yolo", "resnet", "sdxl", "flux-",
        "ollama", "vllm", "gguf", "lora", "qlora", "cuda", "onnx", "tensorrt", "utf-8",
        "utf-16", "sha-256", "sha-512", "http/", "https/", "tls-", "iso-8601", "base64",
        "openai", "anthropic", "cohere", "jina-", "minilm", "mpnet", "fp16", "bf16",
    ];
    if MODEL_AND_TECH_DENYLIST.iter().any(|kw| low.contains(kw)) {
        return true;
    }
    // Reject CamelCase model/product names (e.g. `Model3-Pro`, `Vision2-Lite`) where a segment
    // starts with an uppercase letter followed by 3+ lowercase letters.
    for seg in tok.split(|c: char| c == '-' || c == '/' || c == '.') {
        let mut chars = seg.chars();
        if let Some(first) = chars.next()
            && first.is_ascii_uppercase()
        {
            let lower_count = chars.filter(|c| c.is_ascii_lowercase()).count();
            if lower_count >= 3 {
                return true;
            }
        }
    }
    false
}

/// Strips a leading user instruction prefix before `:` (e.g. `"Ekstrak semua entiti arkib dan tukar tarikh Hijri kepada Masihi:"`)
/// so prompt words like `"arkib dan"` are never falsely extracted as archival entities.
pub fn strip_ner_prompt_prefix(input: &str) -> &str {
    let trimmed = input.trim();
    if let Some((prefix, rest)) = trimmed.split_once(':') {
        let rest_t = rest.trim();
        let pre_low = prefix.to_ascii_lowercase();
        let is_instruction = !rest_t.is_empty()
            && prefix.len() <= 240
            && (pre_low.contains("ekstrak")
                || pre_low.contains("extract")
                || pre_low.contains("entiti")
                || pre_low.contains("entity")
                || pre_low.contains("ner")
                || pre_low.contains("analisis")
                || pre_low.contains("analyze")
                || pre_low.contains("kenal pasti")
                || pre_low.contains("identify")
                || pre_low.contains("senarai")
                || pre_low.contains("list")
                || pre_low.contains("tukar")
                || pre_low.contains("convert")
                || pre_low.contains("hijri")
                || pre_low.contains("masihi")
                || pre_low.contains("berikut")
                || pre_low.contains("teks ini")
                || pre_low.contains("petikan ini")
                || pre_low.contains("dokumen ini")
                || pre_low.contains("from this")
                || pre_low.contains("below"));
        if is_instruction {
            return rest_t.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'));
        }
    }
    trimmed
}

/// Deterministic Malaysian archival NER extractor (`<1ms`, zero LLM overhead).
pub fn extract_archival_ner(text: &str) -> NerResult {
    let text = strip_ner_prompt_prefix(text);
    let mut entities: Vec<NerEntity> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let tokens: Vec<&str> = text.split_whitespace().collect();

    // 1. PERSON (Malaysian honorifics, royal & colonial titles)
    const HONORIFICS: &[&str] = &[
        "tunku", "tun", "tan", "dato'", "dato", "datuk", "datin", "encik", "puan", "cik",
        "haji", "hajah", "hj.", "hj", "sultan", "raja", "dr.", "dr", "prof.", "prof", "yab",
        "yb", "ybhg.", "tuan", "syed", "sharifah", "wan", "nik", "tengku",
        "sir", "lord", "lady", "captain", "capt.", "capt", "colonel", "col.", "col",
        "general", "gen.", "gen", "major", "maj.", "governor", "gabenor", "residen",
        "resident", "ustaz", "ustazah", "sheikh", "syeikh", "imam", "penghulu",
    ];
    let mut i = 0;
    while i < tokens.len() {
        let low = tokens[i].to_lowercase();
        let low_clean = low.trim_matches(|c: char| c == ',' || c == ';');
        if HONORIFICS.contains(&low_clean) && i + 1 < tokens.len() {
            let mut end = i + 1;
            // Handle 2-word honorific "Tan Sri"
            if low_clean == "tan" && tokens[i + 1].to_lowercase().starts_with("sri") {
                end = (i + 2).min(tokens.len());
            }
            while end < tokens.len() && end - i <= 7 {
                let tw = tokens[end].trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':'));
                let tl = tw.to_lowercase();
                if is_title_word(tw)
                    || matches!(tl.as_str(), "bin" | "binti" | "al-haj" | "ibni" | "ts" | "dr" | "madya")
                {
                    end += 1;
                } else {
                    break;
                }
            }
            if end > i + 1 {
                let span = tokens[i..end].join(" ");
                push_unique(&mut entities, &mut seen, "PERSON", &span);
                i = end;
                continue;
            }
        }
        i += 1;
    }

    // 2. ORG (Malaysian ministries, agencies, archives, universities)
    const ORG_PREFIXES: &[&str] = &[
        "arkib", "dewan", "kementerian", "jabatan", "majlis", "universiti", "kerajaan",
        "pejabat", "persatuan", "syarikat", "perbadanan", "institut", "lembaga", "yayasan",
        "perpustakaan", "muzium", "hospital",
    ];
    const ORG_STOP_WORDS: &[&str] = &[
        "apa", "apakah", "siapa", "siapakah", "bagaimana", "mengapa", "kenapa", "bila",
        "bilakah", "mana", "manakah", "what", "who", "how", "why", "when", "where", "which",
        "please", "sila", "tolong", "can", "could", "summarize", "summary", "ringkaskan",
        "ringkas", "senaraikan", "terjemahkan", "translate", "explain", "terangkan", "list",
        "analyze", "analisis",
    ];
    let mut j = 0;
    while j < tokens.len() {
        let clean = tokens[j].trim_matches(|c: char| !c.is_alphabetic());
        if ORG_PREFIXES.contains(&clean.to_lowercase().as_str())
            && !ends_with_sentence_punct(tokens[j])
        {
            let mut end = j + 1;
            while end < tokens.len() && end - j <= 5 {
                if ends_with_sentence_punct(tokens[end - 1]) {
                    break;
                }
                let tw = tokens[end].trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '?' | '!'));
                let tl = tw.to_lowercase();
                if ORG_STOP_WORDS.contains(&tl.as_str()) {
                    break;
                }
                if is_title_word(tw) || matches!(tl.as_str(), "dan" | "negeri" | "negara" | "malaysia") {
                    end += 1;
                } else {
                    break;
                }
            }
            // Trim trailing lowercase connectors (e.g. "arkib dan") so dangling conjunctions never leak into ORG
            while end > j + 1 {
                let last_low = tokens[end - 1]
                    .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '?' | '!'))
                    .to_lowercase();
                if matches!(last_low.as_str(), "dan" | "atau" | "yang" | "di" | "ke" | "dari")
                    || ORG_STOP_WORDS.contains(&last_low.as_str())
                {
                    end -= 1;
                } else {
                    break;
                }
            }
            if end > j + 1 {
                let span = tokens[j..end].join(" ");
                if !span.contains(". ") && !span.contains('?') && !span.contains('!') {
                    push_unique(&mut entities, &mut seen, "ORG", &span);
                }
                j = end;
                continue;
            }
        }
        j += 1;
    }

    // 3. LOCATION (Malaysian states, capitals, regions & place prefixes)
    let low_all = text.to_lowercase();
    const KNOWN_PLACES: &[&str] = &[
        "Kuala Lumpur", "Putrajaya", "Labuan", "Selangor", "Johor", "Perak", "Kelantan",
        "Terengganu", "Pahang", "Kedah", "Perlis", "Pulau Pinang", "Melaka", "Negeri Sembilan",
        "Sabah", "Sarawak", "Malaysia", "Nusantara", "Singapura", "Brunei", "Kota Bharu",
        "Shah Alam", "Ipoh", "Alor Setar", "Kuching", "Kota Kinabalu", "Seremban", "Kuantan",
        "Kuala Kangsar", "Taiping", "Teluk Intan", "Kuala Terengganu", "Kuala Lipis",
        "Kuala Selangor", "Kuala Pilah", "Klang", "Batu Pahat", "Muar", "Johor Bahru",
        "George Town", "Butterworth", "Sungai Petani", "Kangar", "Sibu", "Miri", "Sandakan",
        "Tawau", "Pekan", "Temerloh", "Bentong", "Port Dickson", "Batu Gajah", "Kampar",
        "Tanjung Malim",
    ];
    for &place in KNOWN_PLACES {
        if low_all.contains(&place.to_lowercase()) {
            push_unique(&mut entities, &mut seen, "LOCATION", place);
        }
    }
    const LOC_PREFIXES: &[&str] = &[
        "jalan", "kampung", "bukit", "sungai", "bandar", "taman", "pulau", "kota",
        "istana", "kuala", "teluk", "tanjung", "masjid", "pekan", "daerah", "fort", "port",
    ];
    let mut k = 0;
    while k < tokens.len() {
        let clean = tokens[k].trim_matches(|c: char| !c.is_alphabetic());
        if LOC_PREFIXES.contains(&clean.to_lowercase().as_str()) && k + 1 < tokens.len() {
            let mut end = k + 1;
            while end < tokens.len() && end - k <= 4 && is_title_word(tokens[end]) {
                end += 1;
            }
            if end > k + 1 {
                push_unique(&mut entities, &mut seen, "LOCATION", &tokens[k..end].join(" "));
                k = end;
                continue;
            }
        }
        k += 1;
    }

    // 4. DATE_MASIHI & DATE_HIJRI
    const MASIHI_MONTHS: &[&str] = &[
        "januari", "februari", "mac", "april", "mei", "jun", "julai", "ogos", "september",
        "oktober", "november", "disember", "january", "february", "march", "may", "june",
        "july", "august", "october", "december",
    ];
    const HIJRI_MONTHS: &[&str] = &[
        "muharam", "muharram", "safar", "rabiulawal", "rabiulakhir", "jamadilawal",
        "jamadilakhir", "rejab", "syaaban", "ramadan", "syawal", "zulkaedah", "zulhijjah",
    ];
    for idx in 0..tokens.len() {
        let w_clean = tokens[idx]
            .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '(' | ')'))
            .to_lowercase();
        if MASIHI_MONTHS.contains(&w_clean.as_str()) {
            let start = if idx > 0 && tokens[idx - 1].chars().all(|c| c.is_ascii_digit()) {
                idx - 1
            } else {
                idx
            };
            let end = if idx + 1 < tokens.len()
                && tokens[idx + 1]
                    .trim_matches(|c: char| !c.is_ascii_digit())
                    .len()
                    == 4
            {
                idx + 2
            } else {
                idx + 1
            };
            if end > start + 1 {
                push_unique(&mut entities, &mut seen, "DATE_MASIHI", &tokens[start..end].join(" "));
            }
        } else if HIJRI_MONTHS.contains(&w_clean.as_str()) {
            let start = if idx > 0 && tokens[idx - 1].chars().all(|c| c.is_ascii_digit()) {
                idx - 1
            } else {
                idx
            };
            let mut end = idx + 1;
            if end < tokens.len()
                && tokens[end]
                    .trim_matches(|c: char| !c.is_ascii_digit())
                    .len()
                    == 4
            {
                end += 1;
                if end < tokens.len()
                    && matches!(tokens[end].to_lowercase().trim_matches('.'), "h" | "hijrah" | "hijri")
                {
                    end += 1;
                }
            }
            if end > start + 1 {
                push_unique(&mut entities, &mut seen, "DATE_HIJRI", &tokens[start..end].join(" "));
            }
        }

        // ISO or slash dates: 1957-08-31 or 31/08/1957
        let t_raw = tokens[idx].trim_matches(|c: char| matches!(c, ',' | '.' | ';' | '(' | ')'));
        if (t_raw.len() == 10 && t_raw.chars().filter(|&c| c == '/' || c == '-').count() == 2)
            && t_raw.chars().all(|c| c.is_ascii_digit() || c == '/' || c == '-')
        {
            push_unique(&mut entities, &mut seen, "DATE_MASIHI", t_raw);
        }

        // 5. Archival REF_CODE (e.g. ANM/2024/001, SP-1957-12, FAIL-042)
        if t_raw.len() >= 5
            && (t_raw.contains('/') || t_raw.contains('-'))
            && t_raw.chars().any(|c| c.is_ascii_uppercase())
            && t_raw.chars().any(|c| c.is_ascii_digit())
            && t_raw
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '.' | '(' | ')'))
            && !is_excluded_ref_code(t_raw)
        {
            push_unique(&mut entities, &mut seen, "REF_CODE", t_raw);
        }
    }

    NerResult {
        total_entities: entities.len(),
        entities,
    }
}

// ─── 3. Optical Mark Recognition (OMR) — Checkbox & Selection Box Detector ──

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmrMark {
    pub id: usize,
    pub bbox: [u32; 4], // [x, y, w, h]
    pub state: String,  // "checked" | "unchecked"
    pub fill_ratio: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmrResult {
    pub total_marks: usize,
    pub checked_count: usize,
    pub unchecked_count: usize,
    pub marks: Vec<OmrMark>,
}

/// Deterministic pure-Rust Optical Mark Recognition (OMR) for scanned archival forms.
/// Detects square/near-square bordered checkboxes (12..=48px) and classifies each as
/// `checked` (`[x]`) or `unchecked` (`[ ]`) based on interior dark-pixel fill ratio.
pub fn detect_omr_marks(image_path: &str) -> Result<OmrResult, String> {
    let dyn_img = image::open(image_path).map_err(|e| format!("OMR open failed: {e}"))?;
    let gray = dyn_img.to_luma8();
    let (w, h) = gray.dimensions();
    if w < 24 || h < 24 {
        return Ok(OmrResult {
            total_marks: 0,
            checked_count: 0,
            unchecked_count: 0,
            marks: Vec::new(),
        });
    }

    // Binary dark mask (pixel < 160 = ink)
    let mut dark = vec![false; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            dark[(y * w + x) as usize] = gray.get_pixel(x, y)[0] < 160;
        }
    }

    // Connected-component bounding boxes (4-connected BFS)
    let mut visited = vec![false; (w * h) as usize];
    let mut marks: Vec<OmrMark> = Vec::new();
    let mut stack: Vec<(u32, u32)> = Vec::new();

    for sy in 0..h {
        for sx in 0..w {
            let sidx = (sy * w + sx) as usize;
            if !dark[sidx] || visited[sidx] {
                continue;
            }
            visited[sidx] = true;
            stack.clear();
            stack.push((sx, sy));
            let (mut min_x, mut max_x, mut min_y, mut max_y) = (sx, sx, sy, sy);
            let mut pix_count = 0u32;

            while let Some((cx, cy)) = stack.pop() {
                pix_count += 1;
                if cx < min_x { min_x = cx; }
                if cx > max_x { max_x = cx; }
                if cy < min_y { min_y = cy; }
                if cy > max_y { max_y = cy; }

                let neighbors = [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ];
                for (nx, ny) in neighbors {
                    if nx < w && ny < h {
                        let nidx = (ny * w + nx) as usize;
                        if dark[nidx] && !visited[nidx] {
                            visited[nidx] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }

            let bw = max_x - min_x + 1;
            let bh = max_y - min_y + 1;
            // Candidate checkbox geometry: 12..=48px square-ish frame
            if !(12..=48).contains(&bw) || !(12..=48).contains(&bh) {
                continue;
            }
            let aspect = (bw as f32) / (bh as f32);
            if !(0.75..=1.33).contains(&aspect) || pix_count < 24 {
                continue;
            }

            // Verify all 4 border edges have strong dark-pixel coverage (>= 65%)
            let mut top_ink = 0u32;
            let mut bot_ink = 0u32;
            for x in min_x..=max_x {
                if dark[(min_y * w + x) as usize]
                    || (min_y + 1 <= max_y && dark[((min_y + 1) * w + x) as usize])
                {
                    top_ink += 1;
                }
                if dark[(max_y * w + x) as usize]
                    || (max_y > min_y && dark[((max_y - 1) * w + x) as usize])
                {
                    bot_ink += 1;
                }
            }
            let mut left_ink = 0u32;
            let mut right_ink = 0u32;
            for y in min_y..=max_y {
                if dark[(y * w + min_x) as usize]
                    || (min_x + 1 <= max_x && dark[(y * w + min_x + 1) as usize])
                {
                    left_ink += 1;
                }
                if dark[(y * w + max_x) as usize]
                    || (max_x > min_x && dark[(y * w + max_x - 1) as usize])
                {
                    right_ink += 1;
                }
            }
            let border_ok = (top_ink as f32 / bw as f32) >= 0.65
                && (bot_ink as f32 / bw as f32) >= 0.65
                && (left_ink as f32 / bh as f32) >= 0.65
                && (right_ink as f32 / bh as f32) >= 0.65;
            if !border_ok {
                continue;
            }

            // Measure interior fill density (inset by 3px to exclude the box border)
            let inset = 3u32;
            if bw <= inset * 2 || bh <= inset * 2 {
                continue;
            }
            let mut inner_total = 0u32;
            let mut inner_dark = 0u32;
            for y in (min_y + inset)..=(max_y - inset) {
                for x in (min_x + inset)..=(max_x - inset) {
                    inner_total += 1;
                    if dark[(y * w + x) as usize] {
                        inner_dark += 1;
                    }
                }
            }
            let fill_ratio = if inner_total == 0 {
                0.0
            } else {
                (inner_dark as f32) / (inner_total as f32)
            };
            let state = if fill_ratio >= 0.16 {
                "checked"
            } else {
                "unchecked"
            };
            marks.push(OmrMark {
                id: marks.len() + 1,
                bbox: [min_x, min_y, bw, bh],
                state: state.to_string(),
                fill_ratio: (fill_ratio * 1000.0).round() / 1000.0,
            });
        }
    }

    // Sort top-to-bottom, then left-to-right
    marks.sort_by_key(|m| (m.bbox[1] / 12, m.bbox[0]));
    for (idx, m) in marks.iter_mut().enumerate() {
        m.id = idx + 1;
    }
    let checked_count = marks.iter().filter(|m| m.state == "checked").count();
    let unchecked_count = marks.len() - checked_count;

    Ok(OmrResult {
        total_marks: marks.len(),
        checked_count,
        unchecked_count,
        marks,
    })
}

fn plain_malay_ner_label(raw_label: &str) -> &str {
    match raw_label {
        "REF_CODE" => "Kod Rujukan",
        "ORG" => "Organisasi",
        "PERSON" => "Nama",
        "LOCATION" => "Lokasi",
        "DATE" | "DATE_HIJRI" | "DATE_MASIHI" => "Tarikh",
        other => other,
    }
}

pub fn format_ner_markdown(ner: &NerResult) -> String {
    if ner.entities.is_empty() {
        return "Tiada maklumat atau entiti dikesan dalam teks ini.".to_string();
    }
    let mut md = String::from("### Maklumat & Entiti Dikesan\n\n| Kategori | Nilai |\n| :--- | :--- |\n");
    for e in &ner.entities {
        let label = plain_malay_ner_label(&e.label);
        md.push_str(&format!("| {} | {} |\n", label, e.text.replace('|', " ")));
    }
    md
}

pub fn format_omr_markdown(omr: &OmrResult) -> String {
    if omr.marks.is_empty() {
        return "Tiada kotak tanda (OMR) dikesan dalam imej borang ini.".to_string();
    }
    let mut md = format!(
        "### Pengesanan Tanda Borang (OMR)\n**Jumlah:** {} kotak ({} bertanda `[x]`, {} kosong `[ ]`)\n\n| # | Status | Ketumpatan | Koordinat `[x, y, w, h]` |\n| :---: | :---: | :---: | :--- |\n",
        omr.total_marks, omr.checked_count, omr.unchecked_count
    );
    for m in &omr.marks {
        let badge = if m.state == "checked" { "`[x]` Bertanda" } else { "`[ ]` Kosong" };
        md.push_str(&format!(
            "| {} | {} | {:.1}% | `{:?}` |\n",
            m.id,
            badge,
            m.fill_ratio * 100.0,
            m.bbox
        ));
    }
    md
}

pub fn idp_bundle_json(
    text: &str,
    image_path: Option<&str>,
    hocr_lines: &[HocrLine],
    width: u32,
    height: u32,
) -> Value {
    let ner = extract_archival_ner(text);
    let hocr = generate_hocr("1", width.max(1), height.max(1), hocr_lines);
    let omr = image_path.and_then(|p| detect_omr_marks(p).ok());
    json!({
        "ner": ner,
        "omr": omr,
        "hocr": hocr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hocr_export_contains_bbox_and_rtl() {
        let lines = vec![HocrLine {
            text: "اين ميجا ساي".into(),
            bbox: [10, 20, 300, 64],
            confidence: 0.96,
            is_rtl: true,
        }];
        let html = generate_hocr("1", 400, 200, &lines);
        assert!(html.contains("class=\"ocr_page\""));
        assert!(html.contains("bbox 10 20 300 64; x_wconf 96"));
        assert!(html.contains("dir=\"rtl\""));
        assert!(html.contains("اين ميجا ساي"));
    }

    #[test]
    fn test_archival_ner_extracts_malaysian_entities() {
        let sample = "Surat rasmi ANM/1957/001 daripada Tunku Abdul Rahman di Arkib Negara Malaysia, Kuala Lumpur bertarikh 31 Ogos 1957 bersamaan 5 Safar 1377 H.";
        let ner = extract_archival_ner(sample);
        let has = |lbl: &str, sub: &str| {
            ner.entities
                .iter()
                .any(|e| e.label == lbl && e.text.to_lowercase().contains(&sub.to_lowercase()))
        };
        assert!(has("REF_CODE", "ANM/1957/001"));
        assert!(has("PERSON", "Tunku Abdul Rahman"));
        assert!(has("ORG", "Arkib Negara Malaysia"));
        assert!(has("LOCATION", "Kuala Lumpur"));
        assert!(has("DATE_MASIHI", "31 Ogos 1957"));
        assert!(has("DATE_HIJRI", "5 Safar 1377"));
    }

    #[test]
    fn test_omr_detects_checked_and_unchecked_boxes() {
        let mut img = image::GrayImage::from_pixel(160, 80, image::Luma([255u8]));
        // Draw Box 1 (unchecked): 24x24 at (20, 20)
        for x in 20..44 {
            img.put_pixel(x, 20, image::Luma([0]));
            img.put_pixel(x, 43, image::Luma([0]));
        }
        for y in 20..44 {
            img.put_pixel(20, y, image::Luma([0]));
            img.put_pixel(43, y, image::Luma([0]));
        }
        // Draw Box 2 (checked with X): 24x24 at (80, 20)
        for x in 80..104 {
            img.put_pixel(x, 20, image::Luma([0]));
            img.put_pixel(x, 43, image::Luma([0]));
        }
        for y in 20..44 {
            img.put_pixel(80, y, image::Luma([0]));
            img.put_pixel(103, y, image::Luma([0]));
        }
        for d in 4..20 {
            for t in 0..2 {
                img.put_pixel(80 + d, 20 + d + t, image::Luma([0]));
                img.put_pixel(103 - d, 20 + d + t, image::Luma([0]));
            }
        }
        let path = std::env::temp_dir().join("arkib_omr_unit_test.png");
        img.save(&path).unwrap();
        let res = detect_omr_marks(path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(res.total_marks, 2);
        assert_eq!(res.unchecked_count, 1);
        assert_eq!(res.checked_count, 1);
        assert_eq!(res.marks[0].state, "unchecked");
        assert_eq!(res.marks[1].state, "checked");
    }

    #[test]
    fn test_ner_prompt_stripping_colonial_titles_locations_and_hijri() {
        let prompt = "Ekstrak semua entiti arkib dan tukar tarikh Hijri kepada Masihi: Pada 15 Syawal 1314 H, Sir Frank Swettenham telah menghadap di Istana Iskandariah, Kuala Kangsar, Perak.";
        let stripped = strip_ner_prompt_prefix(prompt);
        assert!(stripped.starts_with("Pada 15 Syawal 1314 H"));

        let ner = extract_archival_ner(prompt);
        let has = |lbl: &str, sub: &str| {
            ner.entities
                .iter()
                .any(|e| e.label == lbl && e.text.to_lowercase().contains(&sub.to_lowercase()))
        };
        assert!(
            !has("ORG", "arkib dan"),
            "Prompt prefix 'arkib dan' must NEVER be extracted as ORG: {:?}",
            ner.entities
        );
        assert!(has("PERSON", "Sir Frank Swettenham"), "Missing Sir Frank Swettenham: {:?}", ner.entities);
        assert!(has("LOCATION", "Istana Iskandariah"), "Missing Istana Iskandariah: {:?}", ner.entities);
        assert!(has("LOCATION", "Kuala Kangsar"), "Missing Kuala Kangsar: {:?}", ner.entities);
        assert!(has("DATE_HIJRI", "15 Syawal 1314"), "Missing DATE_HIJRI: {:?}", ner.entities);

        let hijri = crate::jawi::extract_hijri_colophon_dates(stripped);
        assert!(!hijri.is_empty(), "Expected Hijri-to-Masihi conversion for 15 Syawal 1314 H");
        assert_eq!(hijri[0]["hijri_date"], "15 Syawal 1314H");
    }

    #[test]
    fn test_ner_rejects_org_sentence_fragments_and_ai_model_ref_codes() {
        let sample = "Dokumen ini disimpan di arkib. Apa tarikh penting? Menggunakan Qwen3-Embedding, Llama-3.1-8B, dan BGE-M3 untuk fail ANM/1957/001 dan SP-1957-12 di Arkib Negara Malaysia.";
        let ner = extract_archival_ner(sample);
        let has = |lbl: &str, sub: &str| {
            ner.entities
                .iter()
                .any(|e| e.label == lbl && e.text.to_lowercase().contains(&sub.to_lowercase()))
        };
        assert!(
            !has("ORG", "arkib. apa") && !has("ORG", "arkib apa"),
            "Sentence fragment 'arkib. Apa' must NOT be extracted as ORG: {:?}",
            ner.entities
        );
        assert!(has("ORG", "Arkib Negara Malaysia"), "Genuine ORG must still be extracted: {:?}", ner.entities);
        assert!(
            !has("REF_CODE", "Qwen3-Embedding"),
            "AI model name 'Qwen3-Embedding' must NOT be extracted as REF_CODE: {:?}",
            ner.entities
        );
        assert!(
            !has("REF_CODE", "Llama-3.1-8B") && !has("REF_CODE", "BGE-M3"),
            "AI model names must NOT be extracted as REF_CODE: {:?}",
            ner.entities
        );
        assert!(has("REF_CODE", "ANM/1957/001"), "Genuine REF_CODE ANM/1957/001 missing: {:?}", ner.entities);
        assert!(has("REF_CODE", "SP-1957-12"), "Genuine REF_CODE SP-1957-12 missing: {:?}", ner.entities);

        let md = format_ner_markdown(&ner);
        assert!(md.contains("### Maklumat & Entiti Dikesan"));
        assert!(!md.contains("Archival NER"));
        assert!(md.contains("| Kod Rujukan | ANM/1957/001 |"));
        assert!(md.contains("| Organisasi | Arkib Negara Malaysia |"));
        assert!(!md.contains("`REF_CODE`") && !md.contains("`ORG`"));
    }
}
