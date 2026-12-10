#![forbid(unsafe_code)]

//! 4-Step Regionalized `ms-MY` (DBP) Archival Translation Pipeline:
//! 1. Glossary & Terminology Pre-Injection (Deterministic DBP / Archival Lookup)
//! 2. Regionalized Neural Translation (`ms-MY` via `ARKIB_TRANSLATE_MODEL`, e.g. TranslateGemma / Qwen)
//! 3. Indonesian Leakage Detection Gate (High-Precision Lexicon Scanner + optional FastText `lid.176.bin`)
//! 4. Automated Rewrite / Flagging (Tier A deterministic auto-substitution + Tier B sentence-only LLM rewrite)

use crate::config::{AppConfig, OLLAMA_UNIFORM_NUM_CTX};
use reqwest::Client;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// Step 1: Deterministic English -> Malaysian DBP Archival Glossary Lock-In Table.
const DBP_GLOSSARY: &[(&str, &str)] = &[
    ("public records", "rekod awam"),
    ("national archives", "Arkib Negara"),
    ("archival records", "rekod arkib"),
    ("records", "rekod"),
    ("record", "rekod"),
    ("archives", "arkib"),
    ("archive", "arkib"),
    ("conservation", "pemuliharaan"),
    ("preservation", "pemeliharaan"),
    ("authenticity", "ketulenan"),
    ("manuscript", "manuskrip"),
    ("microfilm", "mikrofilem"),
    ("form", "borang"),
    ("forms", "borang"),
    ("office", "pejabat"),
    ("hospital", "hospital"),
    ("information", "maklumat"),
    ("quality", "kualiti"),
    ("activity", "aktiviti"),
    ("activities", "aktiviti"),
    ("effectiveness", "keberkesanan"),
    ("efficiency", "kecekapan"),
    ("document", "dokumen"),
    ("documents", "dokumen"),
    ("file", "fail"),
    ("files", "fail"),
    ("download", "muat turun"),
    ("upload", "muat naik"),
    ("website", "laman web"),
    ("database", "pangkalan data"),
    ("directory", "direktori"),
    ("catalog", "katalog"),
    ("catalogue", "katalog"),
    ("list", "senarai"),
    ("yesterday", "semalam"),
    ("mold", "kulat"),
    ("mould", "kulat"),
    ("fungus", "kulat"),
    ("damage", "kerosakan"),
    ("photo", "gambar"),
    ("photograph", "gambar"),
    ("digital", "digital"),
    ("electricity", "elektrik"),
    ("vehicle", "kenderaan"),
    ("account", "akaun"),
    ("legal basis", "asas perundangan"),
    ("challenge", "cabaran"),
];

/// Step 3 & 4 (Tier A): Unambiguous Indonesian -> Standard Bahasa Melayu (DBP) lexical fixes.
/// Note: `anda` is intentionally NOT blacklisted because it is standard formal BM (DBP).
const ID_TO_MY_UNAMBIGUOUS: &[(&str, &str)] = &[
    ("rumah sakit", "hospital"),
    ("tim dukungan", "pasukan sokongan"),
    ("siap membantu", "sedia membantu"),
    ("siap untuk membantu", "sedia untuk membantu"),
    ("dasar hukum", "asas perundangan"),
    ("situs web", "laman web"),
    ("listrik", "elektrik"),
    ("mobil", "kereta"),
    ("akun", "akaun"),
    ("arsip", "arkib"),
    ("kearsipan", "kearkiban"),
    ("konservasi", "pemuliharaan"),
    ("informasi", "maklumat"),
    ("kualitas", "kualiti"),
    ("berkualitas", "berkualiti"),
    ("aktivitas", "aktiviti"),
    ("efektivitas", "keberkesanan"),
    ("efisiensi", "kecekapan"),
    ("formulir", "borang"),
    ("kantor", "pejabat"),
    ("berkas", "dokumen"),
    ("seputar", "berkaitan"),
    ("setelah", "selepas"),
    ("butuh", "perlukan"),
    ("membutuhkan", "memerlukan"),
    ("kemarin", "semalam"),
    ("jamur", "kulat"),
    ("merusak", "merosakkan"),
    ("kerusakan", "kerosakan"),
    ("mengunduh", "muat turun"),
    ("unduh", "muat turun"),
    ("mengunggah", "muat naik"),
    ("unggah", "muat naik"),
    ("silakan", "sila"),
    ("tantangan", "cabaran"),
    ("kesulitan", "kesukaran"),
    ("foto", "gambar"),
    ("kalian", "anda semua"),
    ("kamu", "anda"),
    ("gue", "saya"),
    ("banget", "sangat"),
    ("gimana", "bagaimana"),
    ("nggak", "tidak"),
    ("enggak", "tidak"),
];

/// Step 3 (Tier B): Context-sensitive Indonesian markers that trigger a targeted LLM sentence rewrite.
const ID_CONTEXT_MARKERS: &[&str] = &[
    "bisa",
    "daftar",
    "situs",
    "tidak apa-apa",
    "bagaimana cara",
    "bikin",
    "doang",
    "cuman",
    "lo",
];

fn match_case_word(src: &str, replacement: &str) -> String {
    if src.is_empty() {
        return replacement.to_string();
    }
    if src.chars().all(|c| !c.is_alphabetic() || c.is_uppercase()) && src.chars().any(char::is_alphabetic) {
        return replacement.to_uppercase();
    }
    let mut chars = src.chars();
    if let Some(first) = chars.next()
        && first.is_uppercase()
    {
        let mut r_chars = replacement.chars();
        if let Some(rf) = r_chars.next() {
            return format!("{}{}", rf.to_uppercase(), r_chars.as_str());
        }
    }
    replacement.to_string()
}

/// Whole-word / whole-phrase case-insensitive replacement (zero regex overhead, safe Unicode boundaries).
fn replace_whole_phrase_ci(text: &str, needle: &str, replacement: &str) -> (String, usize) {
    let lower_text = text.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if !lower_text.contains(&lower_needle) {
        return (text.to_string(), 0);
    }

    let t_bytes = text.as_bytes();
    let l_bytes = lower_text.as_bytes();
    // Safe fallback if lowercasing changed byte length (rare Unicode)
    if t_bytes.len() != l_bytes.len() {
        return (text.to_string(), 0);
    }

    let nlen = lower_needle.len();
    let mut out = String::with_capacity(text.len() + 16);
    let mut cursor = 0usize;
    let mut hits = 0usize;

    while let Some(rel) = lower_text[cursor..].find(&lower_needle) {
        let start = cursor + rel;
        let end = start + nlen;
        let left_ok = start == 0
            || !text[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let right_ok = end == text.len()
            || !text[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if left_ok && right_ok {
            out.push_str(&text[cursor..start]);
            let orig_slice = &text[start..end];
            out.push_str(&match_case_word(orig_slice, replacement));
            cursor = end;
            hits += 1;
        } else {
            out.push_str(&text[cursor..end]);
            cursor = end;
        }
    }
    out.push_str(&text[cursor..]);
    (out, hits)
}

fn contains_whole_phrase_ci(text: &str, needle: &str) -> bool {
    let (_, hits) = replace_whole_phrase_ci(text, needle, needle);
    hits > 0
}

/// Step 1: Extract only the DBP archival glossary terms that appear in `source_text`.
pub fn extract_glossary_locks(source_text: &str) -> Vec<(&'static str, &'static str)> {
    let mut locked = Vec::new();
    for &(src, dst) in DBP_GLOSSARY {
        if contains_whole_phrase_ci(source_text, src) {
            locked.push((src, dst));
        }
    }
    locked
}

/// Step 3 & 4 (Tier A): Deterministically scan & fix unambiguous Indonesian vocabulary to Standard BM (DBP).
pub fn apply_dbp_lexical_gate(text: &str) -> (String, Vec<String>, Vec<String>) {
    let mut current = text.to_string();
    let mut auto_fixes: Vec<String> = Vec::new();
    for &(id_word, my_word) in ID_TO_MY_UNAMBIGUOUS {
        let (next, hits) = replace_whole_phrase_ci(&current, id_word, my_word);
        if hits > 0 {
            current = next;
            auto_fixes.push(format!("{id_word} -> {my_word} ({hits}x)"));
        }
    }
    let mut context_flags: Vec<String> = Vec::new();
    for &marker in ID_CONTEXT_MARKERS {
        // Exception: "bisa ular" / "bisa racun" is valid Malay ("venom")
        if marker == "bisa" && (contains_whole_phrase_ci(&current, "bisa ular") || contains_whole_phrase_ci(&current, "berbisa")) {
            continue;
        }
        if contains_whole_phrase_ci(&current, marker) {
            context_flags.push(marker.to_string());
        }
    }
    (current, auto_fixes, context_flags)
}

/// Optional FastText `__label__id` confidence check (via `FASTTEXT_BIN` + `models/lid.176.bin`).
fn check_fasttext_id_score(cfg: &AppConfig, sentence: &str) -> Option<f32> {
    let model_path = std::env::var("FASTTEXT_LID_MODEL")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| {
            let p = cfg.project_root.join("models").join("lid.176.bin");
            p.is_file().then_some(p)
        })?;
    let bin = std::env::var("FASTTEXT_BIN").unwrap_or_else(|_| "fasttext".to_string());
    let clean_line = sentence.replace(['\r', '\n'], " ");
    let mut child = Command::new(&bin)
        .arg("predict-prob")
        .arg(&model_path)
        .arg("-")
        .arg("3")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = writeln!(stdin, "{clean_line}");
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let tokens: Vec<&str> = stdout.split_whitespace().collect();
    for pair in tokens.chunks(2) {
        if pair.len() == 2 && pair[0] == "__label__id" {
            return pair[1].parse::<f32>().ok();
        }
    }
    Some(0.0)
}

async fn call_translation_llm(
    http: &Client,
    cfg: &AppConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<(String, String), String> {
    let url = std::env::var("ARKIB_TRANSLATE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg.ollama_url.clone());
    let model = std::env::var("ARKIB_TRANSLATE_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg.vision_model.clone());

    let body = json!({
        "model": model,
        "stream": false,
        "think": false,
        "keep_alive": "30m",
        "options": {
            "temperature": 0.1,
            "num_predict": 1024,
            "num_ctx": OLLAMA_UNIFORM_NUM_CTX
        },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });

    let resp = http
        .post(&url)
        .timeout(Duration::from_secs(120))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Translation model request failed: {e}"))?;
    if !resp.status().is_success() {
        let code = resp.status();
        let err_txt = resp.text().await.unwrap_or_default();
        return Err(format!("Translation model HTTP {code}: {err_txt}"));
    }
    let data = resp
        .json::<Value>()
        .await
        .map_err(|e| format!("Translation model JSON decode failed: {e}"))?;
    let text = data
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .or_else(|| {
            data.get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str)
        })
        .unwrap_or("")
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("Translation model returned empty output.".to_string());
    }
    Ok((text, model))
}

/// Execute the complete 4-Step Regionalized `ms-MY` (DBP) Translation Pipeline.
pub async fn run_dbp_translation_pipeline(
    http: &Client,
    cfg: &AppConfig,
    source_text: &str,
    target_lang: &str,
) -> Value {
    let src = source_text.trim();
    if src.is_empty() {
        return json!({ "status": "rejected", "reason": "Provide text to translate." });
    }

    let tgt_norm = target_lang.trim().to_ascii_lowercase();
    let to_malay = tgt_norm.is_empty()
        || tgt_norm.starts_with("ms")
        || tgt_norm.contains("malay")
        || tgt_norm.contains("melayu")
        || tgt_norm == "bm"
        || tgt_norm == "dbp";
    let target_locale = if to_malay { "ms-MY" } else { "en-GB" };

    let mut stages: Vec<String> = Vec::new();

    // Step 1: Glossary & Terminology Pre-Injection
    let locked_terms = if to_malay {
        extract_glossary_locks(src)
    } else {
        Vec::new()
    };
    let glossary_block = if locked_terms.is_empty() {
        String::new()
    } else {
        let lines: Vec<String> = locked_terms
            .iter()
            .map(|(k, v)| format!("- \"{k}\" => \"{v}\""))
            .collect();
        format!(
            "\nMandatory DBP Malaysian Glossary (MUST use these exact translations):\n{}\n",
            lines.join("\n")
        )
    };
    stages.push(format!(
        "Step 1 · DBP Archival Glossary Pre-Injection ({} term(s) locked)",
        locked_terms.len()
    ));

    // Step 2: Regionalized Neural Translation (ms-MY or en-GB)
    let sys_prompt = if to_malay {
        format!(
            "You are a professional Malaysian government translator for Arkib Negara Malaysia.\n\
             Translate the user's text into strict Standard Bahasa Melayu Malaysia (locale: ms-MY, Dewan Bahasa dan Pustaka).\n\
             NEVER use Indonesian vocabulary (NO: arsip, konservasi, informasi, kualitas, aktivitas, efektivitas, formulir, kantor, rumah sakit, berkas, seputar, setelah, bisa, butuh, kemarin, jamur, merusak, mengunduh, silakan, kamu).\n\
             Output ONLY the translated text without explanations or markdown wrappers.{glossary_block}"
        )
    } else {
        "You are a professional archival translator for the National Archives of Malaysia. \
         Translate the user's text into clear, formal English preserving all names, dates, and archival accuracy. \
         Output ONLY the translated text without explanations."
            .to_string()
    };

    let (raw_translated, model_used) = match call_translation_llm(http, cfg, &sys_prompt, src).await {
        Ok(res) => res,
        Err(reason) => return json!({ "status": "error", "reason": reason }),
    };
    stages.push(format!(
        "Step 2 · Regionalized Neural Translation ({target_locale} via {model_used})"
    ));

    if !to_malay {
        return json!({
            "status": "translated",
            "target_locale": target_locale,
            "model_used": model_used,
            "translated_text": raw_translated,
            "pipeline_stages": stages,
        });
    }

    // Step 3: Indonesian Leakage Detection Gate (Lexicon Scanner + optional FastText lid.176.bin)
    let (mut final_text, auto_fixes, context_flags) = apply_dbp_lexical_gate(&raw_translated);
    let fasttext_id_score = check_fasttext_id_score(cfg, &final_text);
    let fasttext_triggered = fasttext_id_score.is_some_and(|s| s > 0.35);

    stages.push(format!(
        "Step 3 · Indonesian Leakage Gate ({} lexical fix(es), {} context flag(s){})",
        auto_fixes.len(),
        context_flags.len(),
        match fasttext_id_score {
            Some(s) => format!(", FastText __label__id={s:.2}"),
            None => String::new(),
        }
    ));

    // Step 4: Targeted Rewrite (ONLY fires if context flags or FastText __label__id > 0.35 remain!)
    let mut llm_rewritten = false;
    if !context_flags.is_empty() || fasttext_triggered {
        let rewrite_sys = "You are a Dewan Bahasa dan Pustaka (DBP) Malaysian Malay editor. \
            Rewrite the given Malay text into natural Standard Bahasa Melayu Malaysia (ms-MY), \
            replacing any Indonesian phrasing or words with official Malaysian DBP equivalents. \
            Keep the exact meaning, names, and dates. Output ONLY the corrected Malay text.";
        let rewrite_user = format!(
            "Flagged Indonesian markers: {}\nText to polish into Standard BM (ms-MY):\n{}",
            if context_flags.is_empty() {
                "Indonesian phrasing detected by FastText".to_string()
            } else {
                context_flags.join(", ")
            },
            final_text
        );
        if let Ok((rewritten, _)) = call_translation_llm(http, cfg, rewrite_sys, &rewrite_user).await {
            let (rechecked, extra_fixes, _) = apply_dbp_lexical_gate(&rewritten);
            let _ = extra_fixes;
            final_text = rechecked;
            llm_rewritten = true;
            stages.push("Step 4 · Targeted DBP Rewrite executed on flagged text".to_string());
        }
    } else if !auto_fixes.is_empty() {
        stages.push(format!(
            "Step 4 · Deterministic DBP Auto-Substitution applied ({} fix(es), 0 extra LLM tokens)",
            auto_fixes.len()
        ));
    } else {
        stages.push("Step 4 · Clean ms-MY verified (no rewrite needed)".to_string());
    }

    json!({
        "status": "translated",
        "target_locale": target_locale,
        "model_used": model_used,
        "translated_text": final_text,
        "glossary_terms_locked": locked_terms.iter().map(|(k, v)| format!("{k} -> {v}")).collect::<Vec<_>>(),
        "auto_substitutions": auto_fixes,
        "context_flags": context_flags,
        "fasttext_id_score": fasttext_id_score,
        "llm_rewritten": llm_rewritten,
        "pipeline_stages": stages,
        "display_instruction": "Present translated_text verbatim as the final Standard Bahasa Melayu (DBP) translation, followed by a brief 1-line summary of the DBP glossary locks and filtered Indonesian terms."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dbp_glossary_and_indonesian_leakage_gate() {
        let locks = extract_glossary_locks("Please preserve the national archives records and form.");
        assert!(locks.iter().any(|(k, v)| *k == "records" && *v == "rekod"));
        assert!(locks.iter().any(|(k, v)| *k == "form" && *v == "borang"));

        let sample = "Informasi mengenai arsip dan konservasi ini sangat berkualitas untuk kantor anda.";
        let (cleaned, fixes, flags) = apply_dbp_lexical_gate(sample);
        assert!(cleaned.contains("Maklumat"));
        assert!(cleaned.contains("arkib"));
        assert!(cleaned.contains("pemuliharaan"));
        assert!(cleaned.contains("berkualiti"));
        assert!(cleaned.contains("pejabat"));
        assert!(cleaned.contains("anda")); // `anda` is valid standard BM DBP!
        assert!(fixes.len() >= 5);
        assert!(flags.is_empty());
    }
}
