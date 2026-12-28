#![forbid(unsafe_code)]

//! Phase 3 DBP Evaluation & LoRA / SFT Dataset Export Harness (`src/eval_harness.rs`)
//!
//! Provides two zero-network, deterministic pipelines for National Archives Malaysia (ANM)
//! linguistic quality assurance and continuous model adaptation:
//! 1. **DBP Evaluation Harness (`run_dbp_eval_suite`)**:
//!    Runs curated `ms-MY` DBP compliance, Indonesian leakage catching, `-itas -> -iti`
//!    spelling, context false-friend, `di mana -> tempat` calque, classical archival Malay
//!    exemption, and historical glossary-lock test cases offline in <50ms.
//! 2. **LoRA / SFT Training Dataset Export (`export_lora_dataset`)**:
//!    Exports strictly **human-verified** Jawi-to-Rumi corrections from SQLite (`status == "verified"`)
//!    and optional DBP archival glossary / Indonesian-to-Malaysian rewrite pairs into deduplicated
//!    ChatML (`messages`) or Alpaca (`instruction/input/output`) JSONL with a SHA-256 manifest.

use crate::forensics::sha256_bytes;
use crate::jawi::strip_arabic_harakat;
use crate::memory::list_jawi_corrections;
use crate::translate::{
    apply_dbp_lexical_gate, apply_false_friends_gate, dbp_glossary_entries,
    extract_glossary_locks, id_to_my_gate_entries,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;

pub const DEFAULT_DBP_EVAL_SUITE_JSON: &str = include_str!("../data/eval/dbp_eval_suite.json");

// ─── DBP Evaluation Suite Types ─────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbpEvalCase {
    pub id: String,
    pub category: String,
    #[serde(default)]
    pub english_source: String,
    pub candidate_malay: String,
    #[serde(default)]
    pub must_contain: Vec<String>,
    #[serde(default)]
    pub must_not_contain: Vec<String>,
    #[serde(default)]
    pub expect_zero_rewrites: bool,
    #[serde(default)]
    pub expected_glossary_locks: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbpEvalCaseResult {
    pub id: String,
    pub category: String,
    pub passed: bool,
    pub input_malay: String,
    pub output_malay: String,
    pub fixes_applied: Vec<String>,
    pub context_flags: Vec<String>,
    pub locked_glossary_keys: Vec<String>,
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbpEvalReport {
    pub generated_at: String,
    pub total_cases: usize,
    pub passed_cases: usize,
    pub failed_cases: usize,
    pub pass_rate: f64,
    pub indonesian_leakage_cases: usize,
    pub indonesian_leakage_passed: usize,
    pub leakage_catch_rate: f64,
    pub false_positive_rewrites: usize,
    pub glossary_locks_expected: usize,
    pub glossary_locks_hit: usize,
    pub glossary_lock_hit_rate: f64,
    pub results: Vec<DbpEvalCaseResult>,
}

/// Loads DBP evaluation cases from `eval_path` if provided and readable, otherwise falls back
/// to the embedded `data/eval/dbp_eval_suite.json` suite.
pub fn load_dbp_eval_cases(eval_path: Option<&Path>) -> Result<Vec<DbpEvalCase>, String> {
    let raw = match eval_path {
        Some(p) => std::fs::read_to_string(p)
            .map_err(|e| format!("Failed reading eval suite {}: {e}", p.display()))?,
        None => DEFAULT_DBP_EVAL_SUITE_JSON.to_string(),
    };
    serde_json::from_str::<Vec<DbpEvalCase>>(&raw)
        .map_err(|e| format!("Failed parsing DBP eval suite JSON: {e}"))
}

/// Executes the deterministic DBP `ms-MY` lexical, spelling, false-friend, calque, classical
/// exemption, and glossary-lock evaluation suite.
pub fn run_dbp_eval_cases(cases: &[DbpEvalCase]) -> DbpEvalReport {
    let mut results = Vec::with_capacity(cases.len());
    let mut passed_cases = 0usize;
    let mut leakage_total = 0usize;
    let mut leakage_passed = 0usize;
    let mut false_positive_rewrites = 0usize;
    let mut glossary_expected = 0usize;
    let mut glossary_hit = 0usize;

    for case in cases {
        let (lex_out, mut fixes, context_flags) = apply_dbp_lexical_gate(&case.candidate_malay);
        let (final_out, ff_fixes) = if case.english_source.trim().is_empty() {
            (lex_out, Vec::new())
        } else {
            apply_false_friends_gate(&case.english_source, &lex_out)
        };
        fixes.extend(ff_fixes);

        let locked = if case.english_source.trim().is_empty() {
            Vec::new()
        } else {
            extract_glossary_locks(&case.english_source)
        };
        let locked_keys: Vec<String> = locked.into_iter().map(|(k, _)| k).collect();

        let mut failures = Vec::new();
        for needle in &case.must_contain {
            if !final_out.contains(needle) {
                failures.push(format!("missing expected substring: '{needle}'"));
            }
        }
        for forbidden in &case.must_not_contain {
            if final_out.contains(forbidden) {
                failures.push(format!("retained forbidden substring: '{forbidden}'"));
            }
        }
        if case.expect_zero_rewrites && (!fixes.is_empty() || final_out != case.candidate_malay) {
            false_positive_rewrites += 1;
            failures.push(format!(
                "false-positive rewrite on pure/classical Malay: {:?}",
                fixes
            ));
        }

        for exp_key in &case.expected_glossary_locks {
            glossary_expected += 1;
            if locked_keys
                .iter()
                .any(|k| k.eq_ignore_ascii_case(exp_key))
            {
                glossary_hit += 1;
            } else {
                failures.push(format!("missing expected glossary lock: '{exp_key}'"));
            }
        }

        let passed = failures.is_empty();
        if passed {
            passed_cases += 1;
        }
        let is_leakage_cat = matches!(
            case.category.as_str(),
            "indonesian_leakage"
                | "spelling_itas_gate"
                | "false_friends"
                | "dbp_calque"
                | "mixed_classical_modern"
        ) && !case.expect_zero_rewrites;
        if is_leakage_cat {
            leakage_total += 1;
            if passed {
                leakage_passed += 1;
            }
        }

        results.push(DbpEvalCaseResult {
            id: case.id.clone(),
            category: case.category.clone(),
            passed,
            input_malay: case.candidate_malay.clone(),
            output_malay: final_out,
            fixes_applied: fixes,
            context_flags,
            locked_glossary_keys: locked_keys,
            failures,
        });
    }

    let total_cases = cases.len();
    let failed_cases = total_cases.saturating_sub(passed_cases);
    let pass_rate = if total_cases == 0 {
        1.0
    } else {
        passed_cases as f64 / total_cases as f64
    };
    let leakage_catch_rate = if leakage_total == 0 {
        1.0
    } else {
        leakage_passed as f64 / leakage_total as f64
    };
    let glossary_lock_hit_rate = if glossary_expected == 0 {
        1.0
    } else {
        glossary_hit as f64 / glossary_expected as f64
    };

    DbpEvalReport {
        generated_at: Utc::now().to_rfc3339(),
        total_cases,
        passed_cases,
        failed_cases,
        pass_rate,
        indonesian_leakage_cases: leakage_total,
        indonesian_leakage_passed: leakage_passed,
        leakage_catch_rate,
        false_positive_rewrites,
        glossary_locks_expected: glossary_expected,
        glossary_locks_hit: glossary_hit,
        glossary_lock_hit_rate,
        results,
    }
}

pub fn run_default_dbp_eval_suite(eval_path: Option<&Path>) -> Result<DbpEvalReport, String> {
    let cases = load_dbp_eval_cases(eval_path)?;
    Ok(run_dbp_eval_cases(&cases))
}

// ─── LoRA / SFT Dataset Export Harness ──────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoraExportFormat {
    Chatml,
    Alpaca,
}

impl LoraExportFormat {
    pub fn from_str_val(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "chatml" | "openai" | "messages" => Ok(Self::Chatml),
            "alpaca" | "instruction" => Ok(Self::Alpaca),
            other => Err(format!(
                "Invalid LoRA export format '{other}' (expected chatml or alpaca)"
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoraExportOptions {
    pub format: LoraExportFormat,
    pub include_jawi_verified: bool,
    pub include_dbp_glossary: bool,
    pub include_id_to_my_gate: bool,
    pub max_lexicon_rows: usize,
}

impl Default for LoraExportOptions {
    fn default() -> Self {
        Self {
            format: LoraExportFormat::Chatml,
            include_jawi_verified: true,
            include_dbp_glossary: true,
            include_id_to_my_gate: true,
            max_lexicon_rows: 500,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoraExportManifest {
    pub generated_at: String,
    pub format: LoraExportFormat,
    pub total_rows: usize,
    pub jawi_verified_rows: usize,
    pub dbp_glossary_rows: usize,
    pub id_to_my_rewrite_rows: usize,
    pub dataset_sha256: String,
    pub output_path: Option<String>,
}

fn format_sft_row(
    format: LoraExportFormat,
    system_prompt: &str,
    user_input: &str,
    assistant_output: &str,
    source_tag: &str,
) -> Value {
    match format {
        LoraExportFormat::Chatml => json!({
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_input },
                { "role": "assistant", "content": assistant_output }
            ],
            "metadata": { "source": source_tag }
        }),
        LoraExportFormat::Alpaca => json!({
            "instruction": system_prompt,
            "input": user_input,
            "output": assistant_output,
            "source": source_tag
        }),
    }
}

/// Builds deduplicated LoRA / SFT JSONL rows from:
/// 1. Strictly **verified** human Jawi-to-Rumi corrections in SQLite (`status == "verified"`),
/// 2. Official DBP English->Malay archival glossary pairs (`dbp_glossary.tsv`), and
/// 3. Indonesian->Malaysian DBP rewrite pairs (`id_to_my_gate.tsv`).
///
/// Strips any accidental Arabic harakat marks before serialization and returns
/// `(jsonl_lines, LoraExportManifest)`.
pub fn build_lora_dataset_lines(
    base_data_dir: &Path,
    opts: &LoraExportOptions,
) -> Result<(Vec<String>, LoraExportManifest), String> {
    let mut lines: Vec<String> = Vec::new();
    let mut dedup: HashSet<String> = HashSet::new();
    let mut jawi_verified_rows = 0usize;
    let mut dbp_glossary_rows = 0usize;
    let mut id_to_my_rewrite_rows = 0usize;

    let jawi_sys = "You are an archival Jawi-to-Rumi specialist for Arkib Negara Malaysia (ANM). Transliterate the Jawi text accurately into Standard Bahasa Melayu Malaysia (DBP) Rumi without Arabic harakat.";
    let glossary_sys = "You are a Dewan Bahasa dan Pustaka (DBP) archival translator for Arkib Negara Malaysia. Translate English archival terminology strictly into Standard Bahasa Melayu Malaysia (ms-MY), avoiding Indonesian vocabulary.";
    let rewrite_sys = "You are a Dewan Bahasa dan Pustaka (DBP) Malaysian Malay editor. Rewrite Indonesian terms into natural Standard Bahasa Melayu Malaysia (ms-MY).";

    // 1. Human-verified Jawi corrections ONLY (strictly excludes pending/unverified entries!)
    if opts.include_jawi_verified
        && let Ok(entries) = list_jawi_corrections(base_data_dir, "verified")
    {
        for entry in entries {
            if entry.status != "verified" {
                continue;
            }
            let jawi = strip_arabic_harakat(entry.jawi.trim());
            let rumi = entry.rumi.trim();
            if jawi.is_empty() || rumi.is_empty() {
                continue;
            }
            let key = format!("jawi:{jawi}=>{rumi}");
            if !dedup.insert(key) {
                continue;
            }
            let row = format_sft_row(
                opts.format,
                jawi_sys,
                &format!("Transliterate Jawi to Standard Rumi (DBP): {jawi}"),
                rumi,
                "jawi_verified_correction",
            );
            let serialized = serde_json::to_string(&row)
                .map_err(|e| format!("Failed serializing Jawi LoRA row: {e}"))?;
            lines.push(serialized);
            jawi_verified_rows += 1;
        }
    }

    // 2. DBP archival glossary pairs
    if opts.include_dbp_glossary {
        for (en_term, ms_term) in dbp_glossary_entries().iter().take(opts.max_lexicon_rows) {
            let key = format!("gloss:{}=>{}", en_term.to_ascii_lowercase(), ms_term);
            if !dedup.insert(key) {
                continue;
            }
            let row = format_sft_row(
                opts.format,
                glossary_sys,
                &format!("Translate archival term to Standard Bahasa Malaysia (DBP): {en_term}"),
                ms_term,
                "dbp_glossary",
            );
            let serialized = serde_json::to_string(&row)
                .map_err(|e| format!("Failed serializing glossary LoRA row: {e}"))?;
            lines.push(serialized);
            dbp_glossary_rows += 1;
        }
    }

    // 3. Indonesian -> Malaysian DBP rewrite pairs
    if opts.include_id_to_my_gate {
        for (id_term, my_term) in id_to_my_gate_entries().iter().take(opts.max_lexicon_rows) {
            let key = format!("id2my:{}=>{}", id_term.to_ascii_lowercase(), my_term);
            if !dedup.insert(key) {
                continue;
            }
            let row = format_sft_row(
                opts.format,
                rewrite_sys,
                &format!("Rewrite this Indonesian term into Standard Bahasa Malaysia (DBP): {id_term}"),
                my_term,
                "id_to_my_gate",
            );
            let serialized = serde_json::to_string(&row)
                .map_err(|e| format!("Failed serializing id_to_my LoRA row: {e}"))?;
            lines.push(serialized);
            id_to_my_rewrite_rows += 1;
        }
    }

    let joined = if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    };
    let dataset_sha256 = sha256_bytes(joined.as_bytes());

    let manifest = LoraExportManifest {
        generated_at: Utc::now().to_rfc3339(),
        format: opts.format,
        total_rows: lines.len(),
        jawi_verified_rows,
        dbp_glossary_rows,
        id_to_my_rewrite_rows,
        dataset_sha256,
        output_path: None,
    };
    Ok((lines, manifest))
}

/// Writes the LoRA / SFT JSONL dataset and sibling `.manifest.json` file to disk.
pub fn export_lora_dataset_to_file(
    base_data_dir: &Path,
    output_path: &Path,
    opts: &LoraExportOptions,
) -> Result<LoraExportManifest, String> {
    let (lines, mut manifest) = build_lora_dataset_lines(base_data_dir, opts)?;
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating output dir {}: {e}", parent.display()))?;
    }
    let body = if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    };
    std::fs::write(output_path, body.as_bytes())
        .map_err(|e| format!("Failed writing LoRA JSONL {}: {e}", output_path.display()))?;

    let out_str = output_path.to_string_lossy().to_string();
    manifest.output_path = Some(out_str.clone());

    let manifest_path = output_path.with_extension("manifest.json");
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("Failed serializing manifest JSON: {e}"))?;
    std::fs::write(&manifest_path, manifest_json.as_bytes())
        .map_err(|e| format!("Failed writing manifest {}: {e}", manifest_path.display()))?;

    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::record_jawi_correction_v2;

    #[test]
    fn test_dbp_eval_suite_passes_with_zero_false_positives() {
        let report = run_default_dbp_eval_suite(None).expect("embedded DBP eval suite must load");
        assert!(report.total_cases >= 18);
        assert_eq!(
            report.failed_cases, 0,
            "All DBP eval cases must pass; failures: {:?}",
            report
                .results
                .iter()
                .filter(|r| !r.passed)
                .collect::<Vec<_>>()
        );
        assert_eq!(report.false_positive_rewrites, 0);
        assert!((report.pass_rate - 1.0).abs() < 1e-9);
        assert!((report.leakage_catch_rate - 1.0).abs() < 1e-9);
        assert!((report.glossary_lock_hit_rate - 1.0).abs() < 1e-9);
    }

    #[test]
    fn test_lora_export_includes_only_verified_jawi_and_strips_harakat() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "arkib_lora_eval_test_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        // 1. Insert 1 pending (unverified) Jawi correction and 1 admin-verified Jawi correction
        record_jawi_correction_v2(
            &tmp_dir,
            "ڤرليمن_pending",
            "ڤرليمن",
            "parlimen",
            Some("guest1"),
            false,
        )
        .unwrap();
        record_jawi_correction_v2(
            &tmp_dir,
            "اركيب_verified",
            "أَرْكِيبْ نَڬارا", // contains Arabic harakat that must be stripped on export
            "Arkib Negara",
            Some("admin"),
            true,
        )
        .unwrap();

        let out_jsonl = tmp_dir.join("arkib_lora_chatml.jsonl");
        let opts = LoraExportOptions {
            format: LoraExportFormat::Chatml,
            include_jawi_verified: true,
            include_dbp_glossary: true,
            include_id_to_my_gate: true,
            max_lexicon_rows: 10,
        };
        let manifest = export_lora_dataset_to_file(&tmp_dir, &out_jsonl, &opts)
            .expect("export LoRA dataset");

        assert_eq!(manifest.jawi_verified_rows, 1, "Pending row must NOT be exported");
        assert!(manifest.dbp_glossary_rows > 0);
        assert!(manifest.id_to_my_rewrite_rows > 0);
        assert_eq!(manifest.dataset_sha256.len(), 64);

        let raw = std::fs::read_to_string(&out_jsonl).unwrap();
        assert!(raw.contains("Arkib Negara"));
        assert!(!raw.contains("parlimen"), "Unverified pending correction leaked into LoRA export");
        assert!(!raw.contains('\u{064E}'), "Arabic harakat (fatha) must be stripped");

        // Verify valid JSONL + Alpaca format too
        for ln in raw.lines() {
            let v: Value = serde_json::from_str(ln).expect("each JSONL line must parse");
            assert!(v.get("messages").and_then(Value::as_array).is_some());
        }

        let alpaca_opts = LoraExportOptions {
            format: LoraExportFormat::Alpaca,
            include_jawi_verified: true,
            include_dbp_glossary: false,
            include_id_to_my_gate: false,
            max_lexicon_rows: 0,
        };
        let (alpaca_lines, alpaca_manifest) =
            build_lora_dataset_lines(&tmp_dir, &alpaca_opts).unwrap();
        assert_eq!(alpaca_manifest.total_rows, 1);
        let first: Value = serde_json::from_str(&alpaca_lines[0]).unwrap();
        assert!(first.get("instruction").is_some());
        assert_eq!(first["output"].as_str(), Some("Arkib Negara"));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
