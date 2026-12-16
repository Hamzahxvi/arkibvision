//! 3-Tier Agent Memory, Verifiable Reflection Store & Reusable Skill Registry
//!
//! - **Working Memory:** Held per-turn in `ExecutionContext` (compact JSON + artifact IDs).
//! - **Episodic Memory (`data/memory/episodes.jsonl`):** Compact 2-line task summaries for recall.
//! - **Procedural Memory:**
//!   - `data/memory/reflections.jsonl`: Structured lessons learned when a first attempt fails or adapts.
//!   - `data/skills/<slug>.json`: Reusable multi-step workflow skills saved directly from chat or MCP.
//! - **Single-LLM Mutex (`OLLAMA_TURN_LOCK`):** Prevents two 4 GB Ollama models from thrashing 16 GB RAM.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static OLLAMA_TURN_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

/// Acquire the global single-LLM guard before invoking any local Ollama model on 16 GB RAM CPU.
pub async fn acquire_ollama_guard() -> tokio::sync::MutexGuard<'static, ()> {
    OLLAMA_TURN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn memory_dir(base: &Path) -> PathBuf {
    let d = base.join("memory");
    let _ = fs::create_dir_all(&d);
    d
}

pub fn skills_dir(base: &Path) -> PathBuf {
    let d = base.join("skills");
    let _ = fs::create_dir_all(&d);
    d
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodeRecord {
    pub task_id: String,
    pub timestamp: u64,
    pub user_intent: String,
    pub agents_used: Vec<String>,
    pub steps: Vec<SkillStep>,
    pub artifact_refs: Vec<String>,
    pub summary: String,
    pub succeeded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflectionNote {
    pub id: String,
    pub timestamp: u64,
    pub agent: String,
    pub failure_pattern: String,
    pub what_went_wrong: String,
    pub fix_rule: String,
    /// `"retry_hint"` (auto-applied non-destructive adaptation) or `"policy_rule"` (staged DRAFT until approved).
    pub tier: String,
    /// `"APPROVED"` or `"DRAFT"`
    pub status: String,
    pub verified_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillStep {
    pub agent: String,
    pub action: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDefinition {
    pub name: String,
    pub slug: String,
    pub description: String,
    pub version: u32,
    pub created_at: u64,
    pub updated_at: u64,
    pub steps: Vec<SkillStep>,
    #[serde(default)]
    pub guards: Vec<String>,
    /// `"APPROVED"` or `"DRAFT"` (Tier 2 safety staging on overwrite)
    pub status: String,
}

pub fn slugify_skill_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('_');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        format!("skill_{}", unix_now())
    } else {
        trimmed
    }
}

pub fn record_episode(base: &Path, ep: &EpisodeRecord) -> Result<(), String> {
    let path = memory_dir(base).join("episodes.jsonl");
    let line = serde_json::to_string(ep).map_err(|e| e.to_string())?;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

pub fn load_recent_episodes(base: &Path, limit: usize) -> Vec<EpisodeRecord> {
    let path = memory_dir(base).join("episodes.jsonl");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut items: Vec<EpisodeRecord> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<EpisodeRecord>(l).ok())
        .collect();
    items.reverse();
    items.truncate(limit);
    items
}

pub fn search_episodes(base: &Path, query: &str, limit: usize) -> Vec<EpisodeRecord> {
    let q = query.trim().to_ascii_lowercase();
    let all = load_recent_episodes(base, 200);
    if q.is_empty() {
        return all.into_iter().take(limit).collect();
    }
    all.into_iter()
        .filter(|ep| {
            ep.user_intent.to_ascii_lowercase().contains(&q)
                || ep.summary.to_ascii_lowercase().contains(&q)
                || ep
                    .agents_used
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(&q))
        })
        .take(limit)
        .collect()
}

pub fn record_reflection(base: &Path, mut note: ReflectionNote) -> Result<ReflectionNote, String> {
    if note.id.trim().is_empty() {
        note.id = format!("ref_{}_{}", note.agent, unix_now());
    }
    if note.timestamp == 0 {
        note.timestamp = unix_now();
    }
    // Non-destructive retry hints auto-apply; policy/archive mutations require Tier 2 approval (DRAFT)
    if note.status.trim().is_empty() {
        note.status = if note.tier == "retry_hint" {
            "APPROVED".to_string()
        } else {
            "DRAFT".to_string()
        };
    }

    let path = memory_dir(base).join("reflections.jsonl");
    let mut existing = load_all_reflections(base);
    if let Some(prev) = existing
        .iter_mut()
        .find(|r| r.agent == note.agent && r.failure_pattern == note.failure_pattern)
    {
        prev.verified_count += 1;
        prev.timestamp = note.timestamp;
        prev.fix_rule = note.fix_rule.clone();
        note = prev.clone();
        rewrite_reflections(&path, &existing)?;
    } else {
        let line = serde_json::to_string(&note).map_err(|e| e.to_string())?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        writeln!(f, "{line}").map_err(|e| e.to_string())?;
    }
    Ok(note)
}

fn rewrite_reflections(path: &Path, items: &[ReflectionNote]) -> Result<(), String> {
    let mut buf = String::new();
    for item in items {
        let line = serde_json::to_string(item).map_err(|e| e.to_string())?;
        buf.push_str(&line);
        buf.push('\n');
    }
    fs::write(path, buf).map_err(|e| e.to_string())
}

pub fn load_all_reflections(base: &Path) -> Vec<ReflectionNote> {
    let path = memory_dir(base).join("reflections.jsonl");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    raw.lines()
        .filter_map(|l| serde_json::from_str::<ReflectionNote>(l).ok())
        .collect()
}

/// Load only the top-K APPROVED reflections for a specific specialist agent (~100 tokens max).
pub fn load_matching_reflections(base: &Path, agent: &str, limit: usize) -> Vec<ReflectionNote> {
    let mut items: Vec<ReflectionNote> = load_all_reflections(base)
        .into_iter()
        .filter(|r| r.status == "APPROVED" && (r.agent == agent || r.agent == "*"))
        .collect();
    items.sort_by(|a, b| {
        b.verified_count
            .cmp(&a.verified_count)
            .then_with(|| b.timestamp.cmp(&a.timestamp))
    });
    items.truncate(limit);
    items
}

pub fn approve_reflection(base: &Path, id: &str) -> Result<ReflectionNote, String> {
    let path = memory_dir(base).join("reflections.jsonl");
    let mut items = load_all_reflections(base);
    let Some(found) = items.iter_mut().find(|r| r.id == id) else {
        return Err(format!("Reflection '{id}' not found"));
    };
    found.status = "APPROVED".to_string();
    let updated = found.clone();
    rewrite_reflections(&path, &items)?;
    Ok(updated)
}

pub fn save_skill(
    base: &Path,
    name: &str,
    description: &str,
    steps: Vec<SkillStep>,
    guards: Vec<String>,
    confirm_overwrite: bool,
) -> Result<(SkillDefinition, Option<Value>), String> {
    if steps.is_empty() {
        return Err("Cannot save a skill with 0 steps".to_string());
    }
    let slug = slugify_skill_name(name);
    let path = skills_dir(base).join(format!("{slug}.json"));
    let now = unix_now();

    let (version, created_at, existing_opt) = if let Ok(raw) = fs::read_to_string(&path)
        && let Ok(prev) = serde_json::from_str::<SkillDefinition>(&raw)
    {
        (prev.version + 1, prev.created_at, Some(prev))
    } else {
        (1, now, None)
    };

    // Tier 2 safety: if overwriting an existing approved skill without explicit confirmation,
    // stage a before/after diff preview as DRAFT instead of silently clobbering.
    if let Some(prev) = existing_opt
        && !confirm_overwrite
    {
        let draft = SkillDefinition {
            name: name.trim().to_string(),
            slug: slug.clone(),
            description: description.trim().to_string(),
            version,
            created_at,
            updated_at: now,
            steps,
            guards,
            status: "DRAFT".to_string(),
        };
        let diff = json!({
            "review_required": true,
            "tier": "Tier 2 (Skill Overwrite)",
            "before_version": prev.version,
            "after_version": draft.version,
            "before_steps": prev.steps.len(),
            "after_steps": draft.steps.len(),
            "confirm_command": format!("save as skill {} --confirm", slug),
        });
        let draft_path = skills_dir(base).join(format!("{slug}.draft.json"));
        let pretty = serde_json::to_string_pretty(&draft).map_err(|e| e.to_string())?;
        fs::write(&draft_path, pretty).map_err(|e| e.to_string())?;
        return Ok((draft, Some(diff)));
    }

    let skill = SkillDefinition {
        name: name.trim().to_string(),
        slug: slug.clone(),
        description: description.trim().to_string(),
        version,
        created_at,
        updated_at: now,
        steps,
        guards,
        status: "APPROVED".to_string(),
    };
    let pretty = serde_json::to_string_pretty(&skill).map_err(|e| e.to_string())?;
    fs::write(&path, pretty).map_err(|e| e.to_string())?;
    let draft_path = skills_dir(base).join(format!("{slug}.draft.json"));
    let _ = fs::remove_file(draft_path);
    Ok((skill, None))
}

pub fn load_skill(base: &Path, name_or_slug: &str) -> Option<SkillDefinition> {
    let slug = slugify_skill_name(name_or_slug);
    let path = skills_dir(base).join(format!("{slug}.json"));
    let raw = fs::read_to_string(&path).ok()?;
    serde_json::from_str::<SkillDefinition>(&raw).ok()
}

pub fn list_skills(base: &Path) -> Vec<SkillDefinition> {
    let dir = skills_dir(base);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("json")
            && !p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .ends_with(".draft.json")
            && let Ok(raw) = fs::read_to_string(&p)
            && let Ok(sk) = serde_json::from_str::<SkillDefinition>(&raw)
        {
            out.push(sk);
        }
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    out
}

// ─── Human-Confirmed Jawi OCR Correction / Word-Split Memory ──────────────────
// Stored separately in `data/memory/jawi_corrections.jsonl` so wrongly merged OCR tokens
// (e.g. `کموراهاتيمو` -> `کموراه هاتيمو` / `kemurah hatimu`) NEVER pollute the official DBP dictionary,
// while automatically repairing/splitting identical OCR mistakes on future chats!

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JawiCorrectionRecord {
    pub timestamp: u64,
    pub raw_ocr: String,
    pub corrected_jawi: String,
    pub corrected_rumi: String,
    pub is_word_split: bool,
}

fn jawi_corrections_path(base: &Path) -> PathBuf {
    memory_dir(base).join("jawi_corrections.jsonl")
}

pub fn record_jawi_correction(
    base: &Path,
    raw_ocr: &str,
    corrected_jawi: &str,
    corrected_rumi: &str,
) -> Result<(JawiCorrectionRecord, usize), String> {
    let raw = crate::jawi::strip_arabic_harakat(raw_ocr).trim().to_string();
    let jawi = crate::jawi::strip_arabic_harakat(corrected_jawi).trim().to_string();
    let rumi = corrected_rumi.trim().to_string();
    if raw.is_empty() || (jawi.is_empty() && rumi.is_empty()) {
        return Err("raw_ocr and at least one of corrected_jawi / corrected_rumi are required".into());
    }
    let dir = memory_dir(base);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let is_word_split =
        jawi.split_whitespace().count() > raw.split_whitespace().count();
    let rec = JawiCorrectionRecord {
        timestamp: unix_now(),
        raw_ocr: raw,
        corrected_jawi: jawi,
        corrected_rumi: rumi,
        is_word_split,
    };
    let line = serde_json::to_string(&rec).map_err(|e| e.to_string())?;
    let path = jawi_corrections_path(base);
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())?;
    let total = load_jawi_corrections_map(base).len();
    Ok((rec, total))
}

/// Remove a human-confirmed Jawi correction from `data/memory/jawi_corrections.jsonl` (Undo support).
pub fn remove_jawi_correction(base: &Path, raw_ocr: &str) -> Result<usize, String> {
    let target = crate::jawi::strip_arabic_harakat(raw_ocr).trim().to_string();
    if target.is_empty() {
        return Err("raw_ocr is required".into());
    }
    let path = jawi_corrections_path(base);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(0);
    };
    let kept: Vec<&str> = raw
        .lines()
        .filter(|ln| {
            serde_json::from_str::<JawiCorrectionRecord>(ln)
                .map(|r| r.raw_ocr != target)
                .unwrap_or(true)
        })
        .collect();
    let new_body = if kept.is_empty() {
        String::new()
    } else {
        format!("{}\n", kept.join("\n"))
    };
    fs::write(&path, new_body).map_err(|e| e.to_string())?;
    Ok(load_jawi_corrections_map(base).len())
}

pub fn load_jawi_corrections_map(base: &Path) -> std::collections::HashMap<String, JawiCorrectionRecord> {
    let mut map = std::collections::HashMap::new();
    let Ok(raw) = fs::read_to_string(jawi_corrections_path(base)) else {
        return map;
    };
    for ln in raw.lines() {
        if let Ok(rec) = serde_json::from_str::<JawiCorrectionRecord>(ln)
            && !rec.raw_ocr.is_empty()
        {
            map.insert(rec.raw_ocr.clone(), rec);
        }
    }
    map
}

fn norm_jawi_lookup_key(s: &str) -> String {
    crate::jawi::strip_arabic_harakat(s)
        .chars()
        .map(|ch| match ch {
            'ک' | 'ڪ' => 'ك',
            'ی' | 'ے' => 'ي',
            'گ' | 'ڬ' | 'ݣ' => 'ݢ',
            'ڨ' | 'ڦ' => 'ڤ',
            'ھ' | 'ۀ' => 'ه',
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Look up a human-confirmed `(jawi, rumi)` pair from `data/memory/jawi_corrections.jsonl`
/// matching either `raw_ocr` or `corrected_jawi` (normalized for `ک`/`ك`, `ي`/`ی`, etc.).
pub fn lookup_learned_jawi_rumi(base: &Path, norm_key: &str) -> Option<(String, String)> {
    let target = norm_jawi_lookup_key(norm_key);
    if target.is_empty() {
        return None;
    }
    let Ok(raw) = fs::read_to_string(jawi_corrections_path(base)) else {
        return None;
    };
    let mut hit: Option<(String, String)> = None;
    for ln in raw.lines() {
        if let Ok(rec) = serde_json::from_str::<JawiCorrectionRecord>(ln)
            && !rec.corrected_rumi.is_empty()
        {
            let k_raw = norm_jawi_lookup_key(&rec.raw_ocr);
            let k_cor = norm_jawi_lookup_key(&rec.corrected_jawi);
            if k_raw == target || (!k_cor.is_empty() && k_cor == target) {
                let disp_jawi = if rec.corrected_jawi.is_empty() {
                    rec.raw_ocr
                } else {
                    rec.corrected_jawi
                };
                hit = Some((disp_jawi, rec.corrected_rumi));
            }
        }
    }
    hit
}

/// Apply human-confirmed Jawi OCR repair / word-split rules to raw OCR text line-by-line
/// BEFORE DBP decoding (e.g. splitting `کموراهاتيمو` -> `کموراه هاتيمو`).
pub fn apply_jawi_corrections_to_raw(base: &Path, raw_text: &str) -> (String, usize) {
    let map = load_jawi_corrections_map(base);
    if map.is_empty() {
        return (raw_text.to_string(), 0);
    }
    let mut applied = 0usize;
    let out_lines: Vec<String> = raw_text
        .lines()
        .map(|ln| {
            let toks: Vec<String> = ln
                .split_whitespace()
                .map(|tok| {
                    let clean = crate::jawi::strip_arabic_harakat(tok);
                    if let Some(rec) = map.get(&clean)
                        && !rec.corrected_jawi.is_empty()
                    {
                        applied += 1;
                        return rec.corrected_jawi.clone();
                    }
                    tok.to_string()
                })
                .collect();
            toks.join(" ")
        })
        .collect();
    (out_lines.join("\n"), applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_3tier_memory_reflections_and_tier2_skill_staging() {
        let tmp = std::env::temp_dir().join(format!("arkib_mem_test_{}", unix_now()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // 1. Episodic memory
        let ep = EpisodeRecord {
            task_id: "t1".into(),
            timestamp: 100,
            user_intent: "clean and read jawi".into(),
            agents_used: vec!["image_restoration".into(), "jawi_htr".into()],
            steps: vec![
                SkillStep {
                    agent: "image_restoration".into(),
                    action: "jawi_manuscript".into(),
                    params: json!({}),
                },
                SkillStep {
                    agent: "jawi_htr".into(),
                    action: "decode".into(),
                    params: json!({}),
                },
            ],
            artifact_refs: vec!["ocr:001".into()],
            summary: "Cleaned and decoded 5 Jawi lines".into(),
            succeeded: true,
        };
        record_episode(&tmp, &ep).unwrap();
        assert_eq!(search_episodes(&tmp, "jawi", 5).len(), 1);

        // 2. Reflection: retry_hint auto-approved, policy_rule held as DRAFT until approved
        let r_hint = record_reflection(
            &tmp,
            ReflectionNote {
                id: String::new(),
                timestamp: 0,
                agent: "jawi_htr".into(),
                failure_pattern: "unknown_ratio_gt_20pct".into(),
                what_went_wrong: "Kraken phase-1 missed bold school Jawi font".into(),
                fix_rule: "Escalate to jawi-ocr-qwen-v2 when unknown DBP word ratio > 20%".into(),
                tier: "retry_hint".into(),
                status: String::new(),
                verified_count: 1,
            },
        )
        .unwrap();
        assert_eq!(r_hint.status, "APPROVED");
        assert_eq!(load_matching_reflections(&tmp, "jawi_htr", 3).len(), 1);

        let r_pol = record_reflection(
            &tmp,
            ReflectionNote {
                id: "ref_policy_1".into(),
                timestamp: 0,
                agent: "dbp_translator".into(),
                failure_pattern: "custom_glossary".into(),
                what_went_wrong: "Domain abbreviation expanded wrong".into(),
                fix_rule: "Preserve ANM as Arkib Negara Malaysia".into(),
                tier: "policy_rule".into(),
                status: String::new(),
                verified_count: 1,
            },
        )
        .unwrap();
        assert_eq!(r_pol.status, "DRAFT");
        assert_eq!(load_matching_reflections(&tmp, "dbp_translator", 3).len(), 0);
        let approved = approve_reflection(&tmp, "ref_policy_1").unwrap();
        assert_eq!(approved.status, "APPROVED");
        assert_eq!(load_matching_reflections(&tmp, "dbp_translator", 3).len(), 1);

        // 3. Skill save + Tier 2 overwrite diff staging + confirm
        let (sk1, diff1) = save_skill(
            &tmp,
            "Manuscript Full Audit",
            "Clean + Jawi HTR",
            ep.steps.clone(),
            vec!["no_harakat".into()],
            false,
        )
        .unwrap();
        assert!(diff1.is_none());
        assert_eq!(sk1.slug, "manuscript_full_audit");
        assert_eq!(sk1.version, 1);
        assert_eq!(list_skills(&tmp).len(), 1);

        // Overwrite without confirm -> staged as DRAFT with diff
        let (sk_draft, diff2) = save_skill(
            &tmp,
            "Manuscript Full Audit",
            "Clean + Jawi HTR + Forensics",
            ep.steps.clone(),
            vec!["no_harakat".into()],
            false,
        )
        .unwrap();
        assert!(diff2.is_some());
        assert_eq!(sk_draft.status, "DRAFT");
        // Live skill is still v1
        assert_eq!(load_skill(&tmp, "manuscript_full_audit").unwrap().version, 1);

        // Confirm overwrite -> v2 committed
        let (sk2, diff3) = save_skill(
            &tmp,
            "Manuscript Full Audit",
            "Clean + Jawi HTR + Forensics",
            ep.steps,
            vec!["no_harakat".into()],
            true,
        )
        .unwrap();
        assert!(diff3.is_none());
        assert_eq!(sk2.version, 2);
        assert_eq!(sk2.status, "APPROVED");

        let _ = fs::remove_dir_all(&tmp);
    }
}
