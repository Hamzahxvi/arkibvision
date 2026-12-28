#![forbid(unsafe_code)]

//! 4-Step Regionalized `ms-MY` (DBP) Archival Translation Pipeline:
//! 1. Glossary & Terminology Pre-Injection (Deterministic DBP / Archival Lookup)
//! 2. Regionalized Neural Translation (`ms-MY` via `ARKIB_TRANSLATE_MODEL`, e.g. TranslateGemma / Qwen)
//! 3. Indonesian Leakage Detection Gate (High-Precision Lexicon Scanner + optional FastText `lid.176.bin`)
//! 4. Automated Rewrite / Flagging (Tier A deterministic auto-substitution + Tier B sentence-only LLM rewrite)

use crate::config::{AppConfig, OLLAMA_UNIFORM_NUM_CTX};
use reqwest::Client;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

const EMBEDDED_DBP_GLOSSARY_TSV: &str = include_str!("../data/lexicon/dbp_glossary.tsv");
const EMBEDDED_ID_TO_MY_GATE_TSV: &str = include_str!("../data/lexicon/id_to_my_gate.tsv");

fn parse_tsv_lexicon(embedded: &str, disk_rel_path: &str) -> Vec<(String, String)> {
    let mut map: HashMap<String, (String, String)> = HashMap::new();
    let mut ingest = |raw: &str| {
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('\t') {
                let k_clean = k.trim();
                let v_clean = v.trim();
                if !k_clean.is_empty() && !v_clean.is_empty() {
                    map.insert(
                        k_clean.to_lowercase(),
                        (k_clean.to_string(), v_clean.to_string()),
                    );
                }
            }
        }
    };
    ingest(embedded);
    // Allow live overrides/additions from data/lexicon/*.tsv without recompiling
    if let Ok(disk_raw) = std::fs::read_to_string(disk_rel_path) {
        ingest(&disk_raw);
    }
    let mut pairs: Vec<(String, String)> = map.into_values().collect();
    // Sort longest phrase first so multi-word terms match before single words
    pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    pairs
}

pub fn dbp_glossary_entries() -> &'static [(String, String)] {
    static GLOSSARY: OnceLock<Vec<(String, String)>> = OnceLock::new();
    GLOSSARY
        .get_or_init(|| parse_tsv_lexicon(EMBEDDED_DBP_GLOSSARY_TSV, "data/lexicon/dbp_glossary.tsv"))
        .as_slice()
}

pub fn id_to_my_gate_entries() -> &'static [(String, String)] {
    static GATE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    GATE.get_or_init(|| {
        parse_tsv_lexicon(EMBEDDED_ID_TO_MY_GATE_TSV, "data/lexicon/id_to_my_gate.tsv")
    })
    .as_slice()
}

/// Valid Standard Bahasa Melayu Malaysia (DBP) words that MUST NEVER be flagged as Indonesian.
const BM_VALID_ALLOWLIST: &[&str] = &[
    "anda",
    "pejabat",
    "percuma",
    "kereta",
    "telefon bimbit",
    "budak",
    "nilai",
    "ayat",
    "lantai",
    "pakai",
    "pusat",
    "bisa ular",
    "berbisa",
];

/// Classical / Archival Malay terms (Hikayat, Surat Diraja, 19th–20th c. ANM manuscripts)
/// explicitly exempted from the Anti-Indonesian leakage gate so historical Malay vocabulary
/// is never falsely flagged or rewritten.
pub const CLASSICAL_ARCHIVAL_EXEMPTIONS: &[&str] = &[
    "bahwa",
    "tiada",
    "maka",
    "syahdan",
    "syahadan",
    "shahadan",
    "arakian",
    "hatta",
    "warkah",
    "titah",
    "alkisah",
    "bermula",
    "adapun",
    "tatkala",
    "sebermula",
    "barang siapa",
];

fn glossary_version_string() -> &'static str {
    static VER: OnceLock<String> = OnceLock::new();
    VER.get_or_init(|| {
        let raw = std::fs::read_to_string("data/lexicon/dbp_glossary.tsv")
            .unwrap_or_else(|_| EMBEDDED_DBP_GLOSSARY_TSV.to_string());
        let mut ver = "2.1.0".to_string();
        let mut updated = "2026-12-14".to_string();
        for line in raw.lines().take(10) {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("# version:") {
                ver = rest.trim().to_string();
            } else if let Some(rest) = t.strip_prefix("# updated:") {
                updated = rest.trim().to_string();
            }
        }
        format!("v{ver} ({updated})")
    })
    .as_str()
}

/// Estimates fraction of common English tokens in a sentence so FastText `lid.176.bin`
/// is skipped on code-switched Malay/English text (> 30% English).
pub fn english_word_ratio(sentence: &str) -> f64 {
    const COMMON_EN: &[&str] = &[
        "the", "and", "for", "with", "that", "this", "from", "have", "please", "upload",
        "download", "file", "files", "records", "archive", "office", "system", "update",
        "before", "after", "your", "our", "you", "can", "should", "into", "about", "settings",
        "click", "save", "backup", "copy", "external", "hard", "drive", "prevent", "data", "loss",
    ];
    let words: Vec<String> = sentence
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()).to_ascii_lowercase())
        .filter(|w| w.len() >= 2)
        .collect();
    if words.is_empty() {
        return 0.0;
    }
    let en_hits = words
        .iter()
        .filter(|w| COMMON_EN.contains(&w.as_str()))
        .count();
    en_hits as f64 / words.len() as f64
}

/// Evaluates tiered FastText gating:
/// - >30% English words -> skip FastText (`"skip_english_mixed"`)
/// - FastText id > 0.60 AND blocklist_hits >= 1 -> `"tier_b_rewrite"`
/// - FastText id in 0.35..=0.60 alone -> `"flag_review_only"` (no auto-rewrite)
pub fn evaluate_fasttext_gate(
    sentence: &str,
    fasttext_id_score: Option<f32>,
    blocklist_hits: usize,
) -> &'static str {
    if english_word_ratio(sentence) > 0.30 {
        return "skip_english_mixed";
    }
    match fasttext_id_score {
        Some(s) if s > 0.60 && blocklist_hits >= 1 => "tier_b_rewrite",
        Some(s) if s >= 0.35 => "flag_review_only",
        _ => "clean",
    }
}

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
    if src.chars().all(|c| !c.is_alphabetic() || c.is_uppercase())
        && src.chars().any(char::is_alphabetic)
    {
        return replacement.to_uppercase();
    }
    let src_words: Vec<&str> = src.split_whitespace().collect();
    let all_title = !src_words.is_empty()
        && src_words.iter().all(|w| {
            w.chars()
                .find(|c| c.is_alphabetic())
                .is_some_and(char::is_uppercase)
        });
    if all_title && src_words.len() >= 2 {
        return replacement
            .split_whitespace()
            .map(|w| {
                let mut chs = w.chars();
                match chs.next() {
                    Some(f) => format!("{}{}", f.to_uppercase(), chs.as_str()),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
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
/// Entries are sorted longest-phrase-first; once a multi-word phrase matches (e.g. "backup copy"),
/// its shorter sub-terms ("backup", "copy") are skipped so they never override the full phrase.
pub fn extract_glossary_locks(source_text: &str) -> Vec<(String, String)> {
    let mut locked: Vec<(String, String)> = Vec::new();
    let mut masked = source_text.to_string();
    for (src, dst) in dbp_glossary_entries() {
        let (next, hits) = replace_whole_phrase_ci(&masked, src, " ");
        if hits > 0 {
            masked = next;
            locked.push((src.clone(), dst.clone()));
        }
    }
    locked
}

/// Spelling Gate: converts Indonesian `-itas` loanword endings to Standard BM (DBP) `-iti`
/// (e.g., kualitas -> kualiti, aktivitas -> aktiviti, kapasitas -> kapasiti, identitas -> identiti).
pub fn apply_spelling_itas_gate(text: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut fixes: Vec<String> = Vec::new();
    let mut word = String::new();

    let flush_word = |w: &str, out: &mut String, fixes: &mut Vec<String>| {
        let low = w.to_ascii_lowercase();
        if w.len() >= 6
            && low.ends_with("itas")
            && low != "veritas"
            && low != "caritas"
            && low != "gravitas"
        {
            let stem = &w[..w.len() - 4];
            let suffix = if w.chars().all(|c| !c.is_alphabetic() || c.is_uppercase()) {
                "ITI"
            } else {
                "iti"
            };
            let fixed = format!("{stem}{suffix}");
            fixes.push(format!("{w} -> {fixed} (spelling -itas -> -iti)"));
            out.push_str(&fixed);
        } else {
            out.push_str(w);
        }
    };

    for ch in text.chars() {
        if ch.is_alphabetic() {
            word.push(ch);
        } else {
            if !word.is_empty() {
                flush_word(&word, &mut out, &mut fixes);
                word.clear();
            }
            out.push(ch);
        }
    }
    if !word.is_empty() {
        flush_word(&word, &mut out, &mut fixes);
    }
    (out, fixes)
}

/// False Friends Gate: checks the English source context before deciding whether a shared
/// Malay/Indonesian word is valid DBP Malay or an Indonesian false-friend leak.
pub fn apply_false_friends_gate(english_source: &str, malay_text: &str) -> (String, Vec<String>) {
    let mut current = malay_text.to_string();
    let mut fixes: Vec<String> = Vec::new();
    let src_low = english_source.to_ascii_lowercase();

    let has_any = |terms: &[&str]| terms.iter().any(|t| contains_whole_phrase_ci(&src_low, t));

    // 1. `bisa`: allowed ONLY if English context = venom/poison; if English = can/able -> `boleh`
    if !has_any(&["venom", "venomous", "poison", "poisonous", "toxic", "toxin"])
        && has_any(&["can", "could", "able", "capable", "may"])
        && contains_whole_phrase_ci(&current, "bisa")
    {
        let (next, hits) = replace_whole_phrase_ci(&current, "bisa", "boleh");
        if hits > 0 {
            current = next;
            fixes.push(format!("false-friend: bisa -> boleh ({hits}x, EN=can)"));
        }
    }

    // 2. `pusing`: if English = dizzy/headache (not turn/spin) -> `pening`
    if has_any(&["dizzy", "dizziness", "headache", "lightheaded", "vertigo"])
        && !has_any(&["turn", "spin", "rotate", "twist"])
        && contains_whole_phrase_ci(&current, "pusing")
    {
        let (next, hits) = replace_whole_phrase_ci(&current, "pusing", "pening");
        if hits > 0 {
            current = next;
            fixes.push(format!("false-friend: pusing -> pening ({hits}x, EN=dizzy)"));
        }
    }

    // 3. `percuma`: if English = useless/in vain (not free) -> `sia-sia`
    if has_any(&["useless", "in vain", "pointless", "futile", "wasted"])
        && !has_any(&["free", "complimentary", "gratis"])
        && contains_whole_phrase_ci(&current, "percuma")
    {
        let (next, hits) = replace_whole_phrase_ci(&current, "percuma", "sia-sia");
        if hits > 0 {
            current = next;
            fixes.push(format!("false-friend: percuma -> sia-sia ({hits}x, EN=useless)"));
        }
    }

    // 4. `budak`: if English = slave (not child/kid) -> `hamba`
    if has_any(&["slave", "slavery", "enslaved", "bondage"])
        && !has_any(&["child", "children", "kid", "kids", "boy", "girl"])
        && contains_whole_phrase_ci(&current, "budak")
    {
        let (next, hits) = replace_whole_phrase_ci(&current, "budak", "hamba");
        if hits > 0 {
            current = next;
            fixes.push(format!("false-friend: budak -> hamba ({hits}x, EN=slave)"));
        }
    }

    // 5. `kereta`: if English = train (not car) -> `kereta api`
    if has_any(&["train", "trains", "railway", "locomotive"])
        && !has_any(&["car", "cars", "automobile", "sedan"])
        && contains_whole_phrase_ci(&current, "kereta")
        && !contains_whole_phrase_ci(&current, "kereta api")
    {
        let (next, hits) = replace_whole_phrase_ci(&current, "kereta", "kereta api");
        if hits > 0 {
            current = next;
            fixes.push(format!("false-friend: kereta -> kereta api ({hits}x, EN=train)"));
        }
    }

    // 6. `pejabat`: if English = official/officer/minister (not office) -> `pegawai`
    if has_any(&["official", "officials", "officer", "dignitary", "functionary"])
        && !has_any(&["office", "offices", "bureau", "department"])
        && contains_whole_phrase_ci(&current, "pejabat")
    {
        let (next, hits) = replace_whole_phrase_ci(&current, "pejabat", "pegawai");
        if hits > 0 {
            current = next;
            fixes.push(format!("false-friend: pejabat -> pegawai ({hits}x, EN=official)"));
        }
    }

    // 7. `committee`: must map to `jawatankuasa`, never `komitmen` (false cognate for commitment)
    if has_any(&["committee", "committees", "subcommittee"])
        && !has_any(&["commitment", "commitments", "committed"])
        && contains_whole_phrase_ci(&current, "komitmen")
    {
        let (next, hits) = replace_whole_phrase_ci(&current, "komitmen", "jawatankuasa");
        if hits > 0 {
            current = next;
            fixes.push(format!(
                "false-friend: komitmen -> jawatankuasa ({hits}x, EN=committee)"
            ));
        }
    }

    (current, fixes)
}

/// DBP Tatabahasa Calque Gate: replaces English relative-clause calque `di mana` ("where")
/// with natural Standard BM `tempat` after location nouns (e.g., `Bilik di mana...` -> `Bilik tempat...`)
/// or `yang` after non-place nouns (e.g., `keadaan di mana...` -> `keadaan yang...`),
/// while preserving valid interrogatives (`Di manakah...?`, `Di mana...`) and `di mana-mana`.
pub fn apply_dbp_calque_gate(text: &str) -> (String, Vec<String>) {
    const PLACE_NOUNS: &[&str] = &[
        "bilik", "dewan", "bangunan", "kawasan", "negeri", "negara", "bandar", "kampung",
        "rumah", "pejabat", "arkib", "muzium", "istana", "sekolah", "mahkamah", "masjid",
        "lokasi", "tapak", "pusat", "jabatan", "ruang", "gudang", "perpustakaan", "stesen",
        "pelabuhan", "hospital", "klinik", "universiti", "kolej", "institut", "balai",
        "kamar", "laman", "taman", "pulau", "daerah", "wilayah", "pekan", "bandaraya",
    ];
    const ABSTRACT_NOUNS: &[&str] = &[
        "keadaan", "situasi", "perkara", "mesyuarat", "dokumen", "surat", "rekod", "proses",
        "sistem", "tahap", "peringkat", "kes", "perjanjian", "laporan", "majlis", "acara",
        "program", "projek", "polisi", "dasar", "tempoh", "masa", "zaman", "era",
    ];

    let mut current = text.to_string();
    let mut fixes: Vec<String> = Vec::new();
    let mut tempat_hits = 0usize;
    let mut yang_hits = 0usize;

    for &noun in PLACE_NOUNS {
        let needle = format!("{noun} di mana");
        let repl = format!("{noun} tempat");
        // Skip if followed by `-mana` (e.g. `di mana-mana`)
        let lower = current.to_lowercase();
        if lower.contains(&format!("{needle}-mana")) {
            continue;
        }
        let (next, hits) = replace_whole_phrase_ci(&current, &needle, &repl);
        if hits > 0 {
            current = next;
            tempat_hits += hits;
        }
    }
    for &noun in ABSTRACT_NOUNS {
        let needle = format!("{noun} di mana");
        let repl = format!("{noun} yang");
        let lower = current.to_lowercase();
        if lower.contains(&format!("{needle}-mana")) {
            continue;
        }
        let (next, hits) = replace_whole_phrase_ci(&current, &needle, &repl);
        if hits > 0 {
            current = next;
            yang_hits += hits;
        }
    }
    if tempat_hits > 0 {
        fixes.push(format!("calque: di mana -> tempat ({tempat_hits}x)"));
    }
    if yang_hits > 0 {
        fixes.push(format!("calque: di mana -> yang ({yang_hits}x)"));
    }
    (current, fixes)
}

/// Step 3 & 4 (Tier A): Deterministically scan & fix unambiguous Indonesian vocabulary to Standard BM (DBP),
/// strictly respecting `BM_VALID_ALLOWLIST` so valid DBP Malay words are never flagged.
pub fn apply_dbp_lexical_gate(text: &str) -> (String, Vec<String>, Vec<String>) {
    let mut current = text.to_string();
    let mut auto_fixes: Vec<String> = Vec::new();
    for (id_word, my_word) in id_to_my_gate_entries() {
        if BM_VALID_ALLOWLIST
            .iter()
            .any(|&ok| ok.eq_ignore_ascii_case(id_word))
            || CLASSICAL_ARCHIVAL_EXEMPTIONS
                .iter()
                .any(|&ok| ok.eq_ignore_ascii_case(id_word))
        {
            continue;
        }
        let (next, hits) = replace_whole_phrase_ci(&current, id_word, my_word);
        if hits > 0 {
            current = next;
            auto_fixes.push(format!("{id_word} -> {my_word} ({hits}x)"));
        }
    }
    let (spelled, spell_fixes) = apply_spelling_itas_gate(&current);
    current = spelled;
    auto_fixes.extend(spell_fixes);
    let (calqued, calque_fixes) = apply_dbp_calque_gate(&current);
    current = calqued;
    auto_fixes.extend(calque_fixes);
    let mut context_flags: Vec<String> = Vec::new();
    for &marker in ID_CONTEXT_MARKERS {
        if CLASSICAL_ARCHIVAL_EXEMPTIONS
            .iter()
            .any(|&ok| ok.eq_ignore_ascii_case(marker))
        {
            continue;
        }
        if marker == "bisa"
            && (contains_whole_phrase_ci(&current, "bisa ular")
                || contains_whole_phrase_ci(&current, "berbisa"))
        {
            continue;
        }
        if contains_whole_phrase_ci(&current, marker) {
            context_flags.push(marker.to_string());
        }
    }
    (current, auto_fixes, context_flags)
}

/// Splits a paragraph into sentences while preserving punctuation so Tier B LLM rewrite
/// ONLY touches flagged sentences and leaves clean sentences (names, Hijri dates, Jawi) untouched.
pub fn split_sentences_preserving_punct(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '.' | '!' | '?' | '\n') {
            let trimmed = cur.trim().to_string();
            if !trimmed.is_empty() {
                sentences.push(trimmed);
            }
            cur.clear();
        }
    }
    let rem = cur.trim().to_string();
    if !rem.is_empty() {
        sentences.push(rem);
    }
    sentences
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

/// Compact DBP historical glossary injected directly into Bahasa Malaysia (`ms-MY`)
/// translation system prompts so key historical terms translate accurately upstream.
pub const DBP_HISTORICAL_GLOSSARY_PAIRS: &[(&str, &str)] = &[
    ("Federation of Malaya", "Persekutuan Tanah Melayu"),
    ("Civil Rights", "Hak Asasi Sivil"),
    ("Space Race", "Perlumbaan Angkasa"),
    ("outer space", "angkasa lepas"),
    ("Soviet Union", "Kesatuan Soviet"),
    ("United States", "Amerika Syarikat"),
    ("Treaty of Rome", "Perjanjian Rom"),
];

/// Renders the compact DBP historical glossary block for upstream system-prompt injection.
pub fn dbp_historical_glossary_prompt_block() -> String {
    let mut out = String::from(
        "\nDBP Historical Glossary (ALWAYS translate these terms accurately in ms-MY):\n",
    );
    for (en, ms) in DBP_HISTORICAL_GLOSSARY_PAIRS {
        out.push_str(&format!("- \"{en}\" -> \"{ms}\"\n"));
    }
    out
}

/// Builds the regionalized Bahasa Malaysia (`ms-MY`) translation system prompt with the
/// compact DBP historical glossary and per-document locked terms injected upstream.
pub fn build_ms_my_translation_system_prompt(locked_terms: &[(String, String)]) -> String {
    let historical_block = dbp_historical_glossary_prompt_block();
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
    format!(
        "You are a professional Malaysian government translator for Arkib Negara Malaysia.\n\
         Translate the user's text into strict Standard Bahasa Melayu Malaysia (locale: ms-MY, Dewan Bahasa dan Pustaka).\n\
         STRICT RULES:\n\
         - Output ONLY Latin-script Bahasa Melayu Malaysia (DBP). NEVER output Chinese, Japanese, or Korean characters.\n\
         - Preserve all proper nouns, titles, acronyms, and historical names verbatim (e.g. Tunku Abdul Rahman — NEVER shorten to Tun, Stadium Merdeka, Sputnik 1, Laika, EEC, Little Rock Nine).\n\
         - NEVER use Indonesian vocabulary (NO: arsip, konservasi, informasi, kualitas, aktivitas, efektivitas, formulir, kantor, rumah sakit, berkas, seputar, setelah, bisa, butuh, kemarin, jamur, merusak, mengunduh, silakan, kamu, Uni Soviet, Amerika Serikat, meluncurkan, diluncurkan, hewan, resmi, Stadion, Maret, Perjanjian Roma — use Kesatuan Soviet, Amerika Syarikat, melancarkan, dilancarkan, haiwan, rasmi, Stadium, Mac, Perjanjian Rom, Asia Tenggara, British).\n\
         - Output ONLY the translated text without explanations or markdown wrappers.{historical_block}{glossary_block}"
    )
}

async fn call_translation_llm(
    http: &Client,
    cfg: &AppConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<(String, String), String> {
    let _inference_permit = crate::orchestrator::acquire_inference_permit().await;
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
    stages.push(format!(
        "Step 1 · DBP Archival Glossary Pre-Injection ({} term(s) locked)",
        locked_terms.len()
    ));

    // Step 2: Regionalized Neural Translation (ms-MY or en-GB)
    let sys_prompt = if to_malay {
        build_ms_my_translation_system_prompt(&locked_terms)
    } else {
        "You are a professional archival translator for the National Archives of Malaysia. \
         Translate the user's text into clear, formal English preserving all names, dates, and archival accuracy. \
         Output ONLY the translated text without explanations."
            .to_string()
    };

    let (mut raw_translated, model_used) =
        match call_translation_llm(http, cfg, &sys_prompt, src).await {
            Ok(res) => res,
            Err(reason) => return json!({ "status": "error", "reason": reason }),
        };
    if to_malay && crate::orchestrator::contains_cjk_chars(&raw_translated) {
        let retry_sys = format!(
            "{sys_prompt}\nCRITICAL RETRY: Your previous output contained forbidden Chinese/Japanese/Korean characters. Output ONLY clean Latin-script Standard Bahasa Melayu Malaysia (DBP)."
        );
        if let Ok((retried, _)) = call_translation_llm(http, cfg, &retry_sys, src).await
            && !retried.trim().is_empty()
            && !crate::orchestrator::contains_cjk_chars(&retried)
        {
            raw_translated = retried;
        }
        raw_translated = crate::orchestrator::strip_cjk_artifacts(&raw_translated);
        stages.push("Step 2b · CJK / Non-Latin Character Guard applied".to_string());
    }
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

    // Step 3: Indonesian Leakage Detection Gate (Blocklist + Spelling -itas->-iti + False Friends + FastText)
    let (mut final_text, mut auto_fixes, context_flags) = apply_dbp_lexical_gate(&raw_translated);
    let (ff_text, ff_fixes) = apply_false_friends_gate(src, &final_text);
    final_text = ff_text;
    auto_fixes.extend(ff_fixes);
    let fasttext_id_score = if english_word_ratio(&final_text) > 0.30 {
        None
    } else {
        check_fasttext_id_score(cfg, &final_text)
    };
    let ft_decision = evaluate_fasttext_gate(
        &final_text,
        fasttext_id_score,
        auto_fixes.len() + context_flags.len(),
    );
    let fasttext_needs_review = ft_decision == "flag_review_only";

    stages.push(format!(
        "Step 3 · Indonesian Leakage Gate ({} lexical fix(es), {} context flag(s), fasttext_gate={})",
        auto_fixes.len(),
        context_flags.len(),
        ft_decision
    ));

    // Step 4: Targeted Sentence-Only Rewrite (ONLY rewrites flagged sentences; preserves names, Hijri dates, Jawi)
    let mut llm_rewritten = false;
    if !context_flags.is_empty() || ft_decision == "tier_b_rewrite" {
        let rewrite_sys = "You are a Dewan Bahasa dan Pustaka (DBP) Malaysian Malay editor. \
            Rewrite ONLY the given sentence into natural Standard Bahasa Melayu Malaysia (ms-MY). \
            STRICTLY preserve all numbers, proper names, Hijri/Masihi dates, and Jawi script verbatim. \
            Output ONLY the corrected sentence.";
        let sentences = split_sentences_preserving_punct(&final_text);
        let mut rebuilt: Vec<String> = Vec::with_capacity(sentences.len());
        for sent in sentences {
            let (_, _, s_flags) = apply_dbp_lexical_gate(&sent);
            let s_ft = if english_word_ratio(&sent) > 0.30 {
                None
            } else {
                check_fasttext_id_score(cfg, &sent)
            };
            let s_should_rewrite = !s_flags.is_empty()
                || evaluate_fasttext_gate(&sent, s_ft, s_flags.len() + auto_fixes.len())
                    == "tier_b_rewrite";
            if s_should_rewrite {
                let rewrite_user = format!(
                    "Flagged Indonesian markers: {}\nSentence to polish into Standard BM (ms-MY):\n{}",
                    if s_flags.is_empty() {
                        "Indonesian phrasing detected by FastText".to_string()
                    } else {
                        s_flags.join(", ")
                    },
                    sent
                );
                if let Ok((rewritten, _)) =
                    call_translation_llm(http, cfg, rewrite_sys, &rewrite_user).await
                {
                    let (rechecked, _, _) = apply_dbp_lexical_gate(&rewritten);
                    rebuilt.push(rechecked);
                    llm_rewritten = true;
                } else {
                    rebuilt.push(sent);
                }
            } else {
                rebuilt.push(sent);
            }
        }
        final_text = rebuilt.join(" ");
        if llm_rewritten {
            stages.push(
                "Step 4 · Targeted Sentence-Only DBP Rewrite executed on flagged sentence(s)"
                    .to_string(),
            );
        }
    } else if fasttext_needs_review {
        stages.push("Step 4 · FastText 0.35-0.60 flagged for review (no auto-rewrite)".to_string());
    } else if !auto_fixes.is_empty() {
        stages.push(format!(
            "Step 4 · Deterministic DBP Auto-Substitution applied ({} fix(es), 0 extra LLM tokens)",
            auto_fixes.len()
        ));
    } else {
        stages.push("Step 4 · Clean ms-MY verified (no rewrite needed)".to_string());
    }

    final_text = crate::orchestrator::postprocess_dbp_malay_output(&final_text, target_locale);

    json!({
        "status": "translated",
        "target_locale": target_locale,
        "model_used": model_used,
        "glossary_version": glossary_version_string(),
        "translated_text": final_text,
        "glossary_terms_locked": locked_terms.iter().map(|(k, v)| format!("{k} -> {v}")).collect::<Vec<_>>(),
        "dbp_glossary_total_entries": dbp_glossary_entries().len(),
        "id_to_my_gate_total_entries": id_to_my_gate_entries().len(),
        "auto_substitutions": auto_fixes,
        "context_flags": context_flags,
        "fasttext_id_score": fasttext_id_score,
        "fasttext_gate_decision": ft_decision,
        "needs_review": fasttext_needs_review,
        "llm_rewritten": llm_rewritten,
        "pipeline_stages": stages,
        "display_instruction": "Present translated_text verbatim as the final Standard Bahasa Melayu (DBP) translation, followed by a brief 1-line summary of the DBP glossary locks and filtered Indonesian terms."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pipeline4_overlapping_glossary_and_version() {
        let locked = extract_glossary_locks("Save a backup copy onto an external hard drive.");
        let keys: Vec<&str> = locked.iter().map(|(k, _)| k.as_str()).collect();
        assert!(keys.contains(&"external hard drive"), "Must lock external hard drive: {keys:?}");
        assert!(!keys.contains(&"hard drive"), "Must NOT double-lock sub-term hard drive: {keys:?}");
        assert!(keys.contains(&"backup copy"), "Must lock backup copy: {keys:?}");
        assert!(!keys.contains(&"copy"), "Must NOT double-lock sub-term copy: {keys:?}");
        assert!(glossary_version_string().starts_with("v2.1.0"));
    }

    #[test]
    fn test_pipeline4_allowlist_case_and_stress() {
        let pure_dbp = "Anda boleh melawat pejabat kami secara percuma dengan kereta atau menggunakan telefon bimbit.";
        let (clean, fixes, flags) = apply_dbp_lexical_gate(pure_dbp);
        assert_eq!(clean, pure_dbp);
        assert!(fixes.is_empty(), "Pure DBP Malay must have 0 fixes: {fixes:?}");
        assert!(flags.is_empty(), "Pure DBP Malay must have 0 flags: {flags:?}");

        let (title_fixed, _, _) = apply_dbp_lexical_gate("Kantor Utama.");
        assert_eq!(title_fixed, "Pejabat Utama.");

        let stress = "Anda bisa unggah dan unduh arsip karena kantor butuh formulir kemarin.";
        let (fixed, s_fixes, s_flags) = apply_dbp_lexical_gate(stress);
        assert!(fixed.contains("muat naik") && fixed.contains("muat turun"));
        assert!(fixed.contains("arkib") && fixed.contains("kerana") && fixed.contains("pejabat"));
        assert!(fixed.contains("borang") && fixed.contains("semalam"));
        assert!(s_flags.contains(&"bisa".to_string()));
        assert!(s_fixes.len() >= 7);

        assert_eq!(
            evaluate_fasttext_gate("Please upload the scanned archive records to your account.", Some(0.90), 2),
            "skip_english_mixed"
        );
        assert_eq!(evaluate_fasttext_gate("Teks Melayu tulen.", Some(0.45), 0), "flag_review_only");
        assert_eq!(evaluate_fasttext_gate("Teks dengan kebocoran.", Some(0.75), 1), "tier_b_rewrite");

        let sents = split_sentences_preserving_punct("Tunku Abdul Rahman 13 Muharam 1324H. Ini bisa diubah.");
        assert_eq!(sents.len(), 2);
        assert!(sents[0].contains("Tunku Abdul Rahman") && sents[0].contains("1324H"));
    }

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

    #[test]
    fn test_spelling_itas_and_false_friends_gates() {
        // 1. Spelling Gate: -itas -> -iti (even on unseen loanwords)
        let (sp, sp_fixes) = apply_spelling_itas_gate("Kapasitas dan identitas serta elastisitas.");
        assert_eq!(sp, "Kapasiti dan identiti serta elastisiti.");
        assert_eq!(sp_fixes.len(), 3);

        // 2. False Friend `bisa`: REJECT when EN=can, ALLOW when EN=venom
        let (b_can, f1) = apply_false_friends_gate("Staff can check records.", "Kakitangan bisa menyemak rekod.");
        assert_eq!(b_can, "Kakitangan boleh menyemak rekod.");
        assert_eq!(f1.len(), 1);
        let (b_venom, f2) = apply_false_friends_gate("Snake venom is deadly.", "Bisa ular amat berbahaya.");
        assert_eq!(b_venom, "Bisa ular amat berbahaya.");
        assert!(f2.is_empty());

        // 3. False Friend `pusing`: REJECT when EN=dizzy -> pening, ALLOW when EN=turn
        let (p_dizzy, f3) = apply_false_friends_gate("I feel dizzy today.", "Saya rasa pusing hari ini.");
        assert_eq!(p_dizzy, "Saya rasa pening hari ini.");
        assert_eq!(f3.len(), 1);
        let (p_turn, f4) = apply_false_friends_gate("Turn the wheel left.", "Pusing roda ke kiri.");
        assert_eq!(p_turn, "Pusing roda ke kiri.");
        assert!(f4.is_empty());

        // 4. False Friends `percuma`, `budak`, `kereta`, `pejabat`
        let (pc, _) = apply_false_friends_gate("All that work was useless.", "Semua kerja itu percuma.");
        assert_eq!(pc, "Semua kerja itu sia-sia.");
        let (kr, _) = apply_false_friends_gate("The train arrives at noon.", "Kereta tiba pada tengah hari.");
        assert_eq!(kr, "Kereta api tiba pada tengah hari.");
        let (pj, _) = apply_false_friends_gate("The government official spoke.", "Pejabat kerajaan berucap.");
        assert_eq!(pj, "Pegawai kerajaan berucap.");
    }

    #[test]
    fn test_classical_archival_exemptions_and_modern_id_block() {
        let classical = "Alkisah bermula maka syahdan arakian hatta tiada warkah titah bahwa negeri ini berdaulat.";
        let (clean_classical, classical_fixes, classical_flags) = apply_dbp_lexical_gate(classical);
        assert_eq!(clean_classical, classical);
        assert!(classical_fixes.is_empty(), "Classical Malay must not be altered: {classical_fixes:?}");
        assert!(classical_flags.is_empty(), "Classical Malay must not trigger flags: {classical_flags:?}");

        let mixed = "Maka warkah ini menyatakan informasi arsip di kantor dengan kualitas tinggi.";
        let (clean_mixed, mixed_fixes, _) = apply_dbp_lexical_gate(mixed);
        assert!(clean_mixed.contains("Maka warkah"), "Classical words must remain untouched: {clean_mixed}");
        assert!(clean_mixed.contains("maklumat"), "Modern ID 'informasi' must be rewritten: {clean_mixed}");
        assert!(clean_mixed.contains("arkib"), "Modern ID 'arsip' must be rewritten: {clean_mixed}");
        assert!(clean_mixed.contains("pejabat"), "Modern ID 'kantor' must be rewritten: {clean_mixed}");
        assert!(clean_mixed.contains("kualiti"), "Modern ID 'kualitas' must be rewritten: {clean_mixed}");
        assert!(!mixed_fixes.is_empty());
    }

    #[test]
    fn test_dbp_calque_di_mana_and_committee_jawatankuasa_gate() {
        // 1. Relative-clause calque `Bilik di mana...` -> `Bilik tempat...`
        let (fixed_place, place_fixes, _) =
            apply_dbp_lexical_gate("Bilik di mana mesyuarat jawatankuasa diadakan telah dibaik pulih.");
        assert_eq!(
            fixed_place,
            "Bilik tempat mesyuarat jawatankuasa diadakan telah dibaik pulih."
        );
        assert!(
            place_fixes.iter().any(|f| f.contains("di mana -> tempat")),
            "Expected calque fix log, got: {place_fixes:?}"
        );

        // 2. Valid interrogative & `di mana-mana` must be preserved
        let (q_clean, q_fixes, _) =
            apply_dbp_lexical_gate("Di manakah pejabat arkib? Rekod itu tidak ditemui di mana-mana.");
        assert_eq!(q_clean, "Di manakah pejabat arkib? Rekod itu tidak ditemui di mana-mana.");
        assert!(q_fixes.is_empty());

        // 3. `committee` locks to `jawatankuasa` in glossary and fixes `komitmen` false friend
        let locks = extract_glossary_locks("The committee approved the archival policy.");
        assert!(
            locks.iter().any(|(k, v)| k == "committee" && v == "jawatankuasa"),
            "Expected committee -> jawatankuasa glossary lock: {locks:?}"
        );
        let (ff, ff_fixes) = apply_false_friends_gate(
            "The committee reviewed the report.",
            "Komitmen telah menyemak laporan tersebut.",
        );
        assert_eq!(ff, "Jawatankuasa telah menyemak laporan tersebut.");
        assert_eq!(ff_fixes.len(), 1);
    }

    #[test]
    fn test_phase1_dbp_historical_glossary_prompt_injection() {
        let block = dbp_historical_glossary_prompt_block();
        let prompt = build_ms_my_translation_system_prompt(&[]);
        let expected_pairs = [
            ("Federation of Malaya", "Persekutuan Tanah Melayu"),
            ("Civil Rights", "Hak Asasi Sivil"),
            ("Space Race", "Perlumbaan Angkasa"),
            ("outer space", "angkasa lepas"),
            ("Soviet Union", "Kesatuan Soviet"),
            ("United States", "Amerika Syarikat"),
            ("Treaty of Rome", "Perjanjian Rom"),
        ];
        for (en, ms) in expected_pairs {
            let needle = format!("\"{en}\" -> \"{ms}\"");
            assert!(
                block.contains(&needle),
                "Historical glossary block missing {needle}: {block}"
            );
            assert!(
                prompt.contains(&needle),
                "ms-MY translation system prompt missing {needle}: {prompt}"
            );
        }
    }
}
