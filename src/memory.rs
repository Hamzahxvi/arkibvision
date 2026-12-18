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

// ─── Human-Confirmed Jawi OCR Correction / Word-Split Memory (SQLite WAL) ─────
// Stored in embedded SQLite (`data/memory/arkib_memory.db`, WAL mode) with a two-state
// anti-poisoning lifecycle (`staged` -> `verified`) and ACID soft-delete (`deleted_at`)
// so single-user typos never poison global future chats and Undo preserves a full audit trail.

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JawiCorrectionRecord {
    pub timestamp: u64,
    pub raw_ocr: String,
    pub corrected_jawi: String,
    pub corrected_rumi: String,
    pub is_word_split: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JawiCorrectionEntry {
    pub id: i64,
    pub raw_ocr: String,
    pub jawi: String,
    pub rumi: String,
    pub status: String,
    pub confirmations: i64,
    pub submitted_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    pub is_word_split: bool,
}

fn jawi_corrections_jsonl_path(base: &Path) -> PathBuf {
    memory_dir(base).join("jawi_corrections.jsonl")
}

pub fn arkib_memory_db_path(base: &Path) -> PathBuf {
    memory_dir(base).join("arkib_memory.db")
}

fn utc_timestamp_str() -> String {
    let secs = unix_now();
    // ISO-8601-like UTC epoch string (zero external chrono dependency)
    format!("utc:{secs}")
}

/// Opens `data/memory/arkib_memory.db` with WAL mode + `synchronous=NORMAL`, ensures the
/// `jawi_corrections` table exists, and performs an idempotent one-time migration from any
/// legacy `data/memory/jawi_corrections.jsonl` (importing existing records as `verified`
/// while leaving the `.jsonl` file intact as a backup).
pub fn open_jawi_db(base: &Path) -> Result<rusqlite::Connection, String> {
    let dir = memory_dir(base);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating memory dir: {e}"))?;
    let db_path = arkib_memory_db_path(base);
    let conn = rusqlite::Connection::open(&db_path)
        .map_err(|e| format!("Failed opening SQLite {}: {e}", db_path.display()))?;

    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA busy_timeout=5000;
         CREATE TABLE IF NOT EXISTS jawi_corrections (
             id            INTEGER PRIMARY KEY AUTOINCREMENT,
             raw_ocr       TEXT NOT NULL DEFAULT '',
             jawi          TEXT NOT NULL,
             rumi          TEXT NOT NULL,
             status        TEXT NOT NULL DEFAULT 'staged',
             confirmations INTEGER NOT NULL DEFAULT 1,
             submitted_by  TEXT,
             created_at    TEXT NOT NULL,
             updated_at    TEXT NOT NULL,
             deleted_at    TEXT
         );
         CREATE INDEX IF NOT EXISTS idx_jawi_corr_active
             ON jawi_corrections(deleted_at, status, raw_ocr, jawi);
         CREATE TABLE IF NOT EXISTS custody_audit_log (
             id            INTEGER PRIMARY KEY AUTOINCREMENT,
             timestamp     TEXT NOT NULL,
             actor         TEXT NOT NULL,
             endpoint      TEXT NOT NULL,
             input_sha256  TEXT NOT NULL,
             output_sha256 TEXT NOT NULL,
             model_version TEXT NOT NULL,
             tool_chain    TEXT NOT NULL,
             status        TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_custody_audit_id
             ON custody_audit_log(id DESC);",
    )
    .map_err(|e| format!("Failed initializing jawi_corrections schema: {e}"))?;

    // Idempotent startup migration from legacy `jawi_corrections.jsonl` if table is empty.
    let existing_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM jawi_corrections", [], |row| row.get(0))
        .unwrap_or(0);
    if existing_count == 0 {
        let jsonl = jawi_corrections_jsonl_path(base);
        if let Ok(raw) = fs::read_to_string(&jsonl) {
            // Deduplicate by raw_ocr (latest wins, matching old JSONL semantics)
            let mut latest: std::collections::BTreeMap<String, JawiCorrectionRecord> =
                std::collections::BTreeMap::new();
            for ln in raw.lines() {
                if let Ok(rec) = serde_json::from_str::<JawiCorrectionRecord>(ln)
                    && !rec.raw_ocr.trim().is_empty()
                {
                    latest.insert(rec.raw_ocr.clone(), rec);
                }
            }
            if !latest.is_empty() {
                let tx = conn
                    .unchecked_transaction()
                    .map_err(|e| format!("SQLite migration tx error: {e}"))?;
                for rec in latest.values() {
                    let ts = format!("utc:{}", rec.timestamp);
                    let jawi_val = if rec.corrected_jawi.trim().is_empty() {
                        rec.raw_ocr.clone()
                    } else {
                        rec.corrected_jawi.clone()
                    };
                    tx.execute(
                        "INSERT INTO jawi_corrections
                            (raw_ocr, jawi, rumi, status, confirmations, submitted_by, created_at, updated_at, deleted_at)
                         VALUES (?1, ?2, ?3, 'verified', 2, 'jsonl_migration', ?4, ?4, NULL)",
                        rusqlite::params![rec.raw_ocr, jawi_val, rec.corrected_rumi, ts],
                    )
                    .map_err(|e| format!("SQLite migration insert error: {e}"))?;
                }
                tx.commit()
                    .map_err(|e| format!("SQLite migration commit error: {e}"))?;
            }
        }
    }

    Ok(conn)
}

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<JawiCorrectionEntry> {
    let raw_ocr: String = row.get(1)?;
    let jawi: String = row.get(2)?;
    let is_word_split = jawi.split_whitespace().count() > raw_ocr.split_whitespace().count().max(1);
    Ok(JawiCorrectionEntry {
        id: row.get(0)?,
        raw_ocr,
        jawi,
        rumi: row.get(3)?,
        status: row.get(4)?,
        confirmations: row.get(5)?,
        submitted_by: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        deleted_at: row.get(9)?,
        is_word_split,
    })
}

fn count_active_corrections(conn: &rusqlite::Connection) -> usize {
    conn.query_row(
        "SELECT COUNT(*) FROM jawi_corrections WHERE deleted_at IS NULL",
        [],
        |row| row.get::<_, i64>(0),
    )
    .unwrap_or(0)
    .max(0) as usize
}

/// Two-state HITL Jawi correction recorder:
/// - New submission starts as `staged` (`confirmations = 1`), or `verified` immediately if `admin_approve == true`.
/// - Repeat submission of an active `(jawi, rumi)` pair increments `confirmations` and auto-promotes
///   to `verified` once `confirmations >= 2` (or immediately if `admin_approve == true`).
pub fn record_jawi_correction_v2(
    base: &Path,
    raw_ocr: &str,
    corrected_jawi: &str,
    corrected_rumi: &str,
    submitted_by: Option<&str>,
    admin_approve: bool,
) -> Result<(JawiCorrectionEntry, usize), String> {
    let raw = crate::jawi::strip_arabic_harakat(raw_ocr).trim().to_string();
    let jawi_in = crate::jawi::strip_arabic_harakat(corrected_jawi).trim().to_string();
    let jawi = if jawi_in.is_empty() { raw.clone() } else { jawi_in };
    let rumi = corrected_rumi.trim().to_string();
    if raw.is_empty() || (jawi.is_empty() && rumi.is_empty()) {
        return Err("raw_ocr and at least one of corrected_jawi / corrected_rumi are required".into());
    }

    let conn = open_jawi_db(base)?;
    let now = utc_timestamp_str();
    let submitter = submitted_by
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // 1. Check if an active exact `(jawi, rumi)` pair already exists -> increment confirmations & auto-promote >= 2
    let existing_same: Option<(i64, i64, String)> = conn
        .query_row(
            "SELECT id, confirmations, status FROM jawi_corrections
             WHERE deleted_at IS NULL AND jawi = ?1 AND rumi = ?2
             ORDER BY id DESC LIMIT 1",
            rusqlite::params![jawi, rumi],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok();

    let target_id: i64 = if let Some((id, conf, cur_status)) = existing_same {
        let new_conf = conf + 1;
        let new_status = if admin_approve || new_conf >= 2 || cur_status == "verified" {
            "verified"
        } else {
            "staged"
        };
        conn.execute(
            "UPDATE jawi_corrections
             SET confirmations = ?1, status = ?2, updated_at = ?3,
                 submitted_by = COALESCE(?4, submitted_by)
             WHERE id = ?5",
            rusqlite::params![new_conf, new_status, now, submitter, id],
        )
        .map_err(|e| format!("Failed updating jawi_correction: {e}"))?;
        id
    } else {
        let init_status = if admin_approve { "verified" } else { "staged" };
        conn.execute(
            "INSERT INTO jawi_corrections
                (raw_ocr, jawi, rumi, status, confirmations, submitted_by, created_at, updated_at, deleted_at)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?6, NULL)",
            rusqlite::params![raw, jawi, rumi, init_status, submitter, now],
        )
        .map_err(|e| format!("Failed inserting jawi_correction: {e}"))?;
        conn.last_insert_rowid()
    };

    let entry = conn
        .query_row(
            "SELECT id, raw_ocr, jawi, rumi, status, confirmations, submitted_by, created_at, updated_at, deleted_at
             FROM jawi_corrections WHERE id = ?1",
            rusqlite::params![target_id],
            row_to_entry,
        )
        .map_err(|e| format!("Failed reading inserted jawi_correction: {e}"))?;
    let total = count_active_corrections(&conn);
    Ok((entry, total))
}

/// ACID soft-delete (`SET deleted_at = ...`) for Undo rollback while preserving full audit trail.
pub fn remove_jawi_correction(base: &Path, raw_ocr: &str) -> Result<usize, String> {
    let target = crate::jawi::strip_arabic_harakat(raw_ocr).trim().to_string();
    if target.is_empty() {
        return Err("raw_ocr is required".into());
    }
    let conn = open_jawi_db(base)?;
    let now = utc_timestamp_str();
    conn.execute(
        "UPDATE jawi_corrections
         SET deleted_at = ?1, updated_at = ?1
         WHERE deleted_at IS NULL AND (raw_ocr = ?2 OR jawi = ?2)",
        rusqlite::params![now, target],
    )
    .map_err(|e| format!("Failed soft-deleting jawi_correction: {e}"))?;
    Ok(count_active_corrections(&conn))
}

/// Promotes a `staged` Jawi correction to `verified` (for Admin Portal approval).
pub fn verify_jawi_correction(
    base: &Path,
    id: Option<i64>,
    raw_ocr: Option<&str>,
    jawi: Option<&str>,
) -> Result<JawiCorrectionEntry, String> {
    let conn = open_jawi_db(base)?;
    let now = utc_timestamp_str();
    let target_id: i64 = if let Some(row_id) = id {
        row_id
    } else {
        let key = raw_ocr
            .or(jawi)
            .map(|s| crate::jawi::strip_arabic_harakat(s).trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "id, raw_ocr, or jawi is required to verify".to_string())?;
        conn.query_row(
            "SELECT id FROM jawi_corrections
             WHERE deleted_at IS NULL AND (raw_ocr = ?1 OR jawi = ?1)
             ORDER BY id DESC LIMIT 1",
            rusqlite::params![key],
            |row| row.get(0),
        )
        .map_err(|_| format!("No active jawi_correction found for `{key}`"))?
    };

    let updated = conn
        .execute(
            "UPDATE jawi_corrections
             SET status = 'verified', updated_at = ?1
             WHERE id = ?2 AND deleted_at IS NULL",
            rusqlite::params![now, target_id],
        )
        .map_err(|e| format!("Failed verifying jawi_correction: {e}"))?;
    if updated == 0 {
        return Err(format!("No active jawi_correction found with id={target_id}"));
    }

    conn.query_row(
        "SELECT id, raw_ocr, jawi, rumi, status, confirmations, submitted_by, created_at, updated_at, deleted_at
         FROM jawi_corrections WHERE id = ?1",
        rusqlite::params![target_id],
        row_to_entry,
    )
    .map_err(|e| format!("Failed reading verified jawi_correction: {e}"))
}

/// Lists active (`deleted_at IS NULL`) Jawi corrections filtered by `status` (`"staged"`, `"verified"`, or `"all"`).
pub fn list_jawi_corrections(
    base: &Path,
    status_filter: &str,
) -> Result<Vec<JawiCorrectionEntry>, String> {
    let conn = open_jawi_db(base)?;
    let filter = status_filter.trim().to_ascii_lowercase();
    let (sql, param): (&str, Option<&str>) = match filter.as_str() {
        "staged" => (
            "SELECT id, raw_ocr, jawi, rumi, status, confirmations, submitted_by, created_at, updated_at, deleted_at
             FROM jawi_corrections WHERE deleted_at IS NULL AND status = ?1 ORDER BY id DESC",
            Some("staged"),
        ),
        "verified" => (
            "SELECT id, raw_ocr, jawi, rumi, status, confirmations, submitted_by, created_at, updated_at, deleted_at
             FROM jawi_corrections WHERE deleted_at IS NULL AND status = ?1 ORDER BY id DESC",
            Some("verified"),
        ),
        _ => (
            "SELECT id, raw_ocr, jawi, rumi, status, confirmations, submitted_by, created_at, updated_at, deleted_at
             FROM jawi_corrections WHERE deleted_at IS NULL ORDER BY id DESC",
            None,
        ),
    };
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let rows = if let Some(p) = param {
        stmt.query_map(rusqlite::params![p], row_to_entry)
    } else {
        stmt.query_map([], row_to_entry)
    }
    .map_err(|e| e.to_string())?;
    for r in rows.flatten() {
        out.push(r);
    }
    Ok(out)
}

/// Loads ONLY active `verified` corrections into a lookup map (anti-poisoning gate:
/// single-user `staged` corrections are never auto-applied globally).
pub fn load_jawi_corrections_map(base: &Path) -> std::collections::HashMap<String, JawiCorrectionRecord> {
    let mut map = std::collections::HashMap::new();
    let Ok(entries) = list_jawi_corrections(base, "verified") else {
        return map;
    };
    for e in entries.into_iter().rev() {
        let key = if e.raw_ocr.is_empty() { e.jawi.clone() } else { e.raw_ocr.clone() };
        map.insert(
            key.clone(),
            JawiCorrectionRecord {
                timestamp: unix_now(),
                raw_ocr: key,
                corrected_jawi: e.jawi,
                corrected_rumi: e.rumi,
                is_word_split: e.is_word_split,
            },
        );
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

/// Look up a `verified` (active, non-deleted) `(jawi, rumi)` pair from SQLite
/// matching either `raw_ocr` or `jawi` (normalized for `ک`/`ك`, `ي`/`ی`, etc.).
/// Anti-poisoning gate: `staged` rows are intentionally excluded from global auto-decoding.
pub fn lookup_learned_jawi_rumi(base: &Path, norm_key: &str) -> Option<(String, String)> {
    let target = norm_jawi_lookup_key(norm_key);
    if target.is_empty() {
        return None;
    }
    let entries = list_jawi_corrections(base, "verified").ok()?;
    for e in entries {
        if e.rumi.is_empty() {
            continue;
        }
        let k_raw = norm_jawi_lookup_key(&e.raw_ocr);
        let k_cor = norm_jawi_lookup_key(&e.jawi);
        if k_raw == target || (!k_cor.is_empty() && k_cor == target) {
            let disp_jawi = if e.jawi.is_empty() { e.raw_ocr } else { e.jawi };
            return Some((disp_jawi, e.rumi));
        }
    }
    None
}

/// Apply `verified` human-confirmed Jawi OCR repair / word-split rules to raw OCR text line-by-line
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

// ─── Immutable SHA-256 Chain-of-Custody Audit Log (UC-PBA-M-DS-DT-03) ─────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustodyAuditEntry {
    pub id: i64,
    pub timestamp: String,
    pub actor: String,
    pub endpoint: String,
    pub input_sha256: String,
    pub output_sha256: String,
    pub model_version: String,
    pub tool_chain: String,
    pub status: String,
}

/// Computes lowercase hex SHA-256 digest of arbitrary bytes (pure safe Rust via `sha2`).
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Appends an immutable chain-of-custody record to `custody_audit_log` in SQLite WAL.
#[allow(clippy::too_many_arguments)]
pub fn record_custody_audit(
    base: &Path,
    actor: &str,
    endpoint: &str,
    input_bytes: &[u8],
    output_bytes: &[u8],
    model_version: &str,
    tool_chain: &str,
    status: &str,
) -> Result<CustodyAuditEntry, String> {
    let conn = open_jawi_db(base)?;
    let ts = utc_timestamp_str();
    let in_hash = sha256_hex(input_bytes);
    let out_hash = sha256_hex(output_bytes);
    conn.execute(
        "INSERT INTO custody_audit_log
            (timestamp, actor, endpoint, input_sha256, output_sha256, model_version, tool_chain, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![ts, actor, endpoint, in_hash, out_hash, model_version, tool_chain, status],
    )
    .map_err(|e| format!("Failed inserting custody_audit_log: {e}"))?;
    let id = conn.last_insert_rowid();
    Ok(CustodyAuditEntry {
        id,
        timestamp: ts,
        actor: actor.to_string(),
        endpoint: endpoint.to_string(),
        input_sha256: in_hash,
        output_sha256: out_hash,
        model_version: model_version.to_string(),
        tool_chain: tool_chain.to_string(),
        status: status.to_string(),
    })
}

/// Queries the most recent `limit` immutable chain-of-custody records (newest first).
pub fn list_custody_audit(base: &Path, limit: usize) -> Result<Vec<CustodyAuditEntry>, String> {
    let conn = open_jawi_db(base)?;
    let capped = limit.clamp(1, 500) as i64;
    let mut stmt = conn
        .prepare(
            "SELECT id, timestamp, actor, endpoint, input_sha256, output_sha256, model_version, tool_chain, status
             FROM custody_audit_log
             ORDER BY id DESC
             LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![capped], |row| {
            Ok(CustodyAuditEntry {
                id: row.get(0)?,
                timestamp: row.get(1)?,
                actor: row.get(2)?,
                endpoint: row.get(3)?,
                input_sha256: row.get(4)?,
                output_sha256: row.get(5)?,
                model_version: row.get(6)?,
                tool_chain: row.get(7)?,
                status: row.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows.flatten() {
        out.push(r);
    }
    Ok(out)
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

    #[test]
    fn test_sqlite_wal_jawi_hitl_lifecycle_migration_and_soft_delete() {
        let tmp = std::env::temp_dir().join(format!("arkib_sqlite_hitl_test_{}", unix_now()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(memory_dir(&tmp)).unwrap();

        // 1. Seed a legacy `.jsonl` file to verify idempotent startup migration -> `verified`
        let jsonl_path = jawi_corrections_jsonl_path(&tmp);
        let legacy = JawiCorrectionRecord {
            timestamp: 1700000000,
            raw_ocr: "ككيلفن".into(),
            corrected_jawi: "كݢيلڠن".into(),
            corrected_rumi: "kegilangan".into(),
            is_word_split: false,
        };
        fs::write(&jsonl_path, format!("{}\n", serde_json::to_string(&legacy).unwrap())).unwrap();

        // Open DB -> verify WAL mode + migrated row + `.jsonl` backup untouched
        let conn = open_jawi_db(&tmp).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        drop(conn);

        assert!(jsonl_path.is_file(), "Legacy .jsonl backup must stay intact");
        let all_after_mig = list_jawi_corrections(&tmp, "all").unwrap();
        assert_eq!(all_after_mig.len(), 1);
        assert_eq!(all_after_mig[0].status, "verified");
        assert_eq!(all_after_mig[0].rumi, "kegilangan");

        // Re-opening must be idempotent (no duplicate rows)
        let _ = open_jawi_db(&tmp).unwrap();
        assert_eq!(list_jawi_corrections(&tmp, "all").unwrap().len(), 1);

        // 2. First submission -> `staged` (must NOT poison global `lookup_learned_jawi_rumi`)
        let (e1, total1) = record_jawi_correction_v2(
            &tmp,
            "ڤراداين",
            "ڤرادابن",
            "peradaban",
            Some("user_a"),
            false,
        )
        .unwrap();
        assert_eq!(e1.status, "staged");
        assert_eq!(e1.confirmations, 1);
        assert_eq!(total1, 2);
        assert!(
            lookup_learned_jawi_rumi(&tmp, "ڤراداين").is_none(),
            "Staged entry must NOT auto-apply globally"
        );

        // 3. Second confirmation of same `(jawi, rumi)` -> auto-promotes to `verified` (`confirmations >= 2`)
        let (e2, _) = record_jawi_correction_v2(
            &tmp,
            "ڤراداين",
            "ڤرادابن",
            "peradaban",
            Some("user_b"),
            false,
        )
        .unwrap();
        assert_eq!(e2.id, e1.id);
        assert_eq!(e2.status, "verified");
        assert_eq!(e2.confirmations, 2);
        let hit = lookup_learned_jawi_rumi(&tmp, "ڤراداين").unwrap();
        assert_eq!(hit.1, "peradaban");

        // 4. Admin verify endpoint promotes a `staged` entry directly to `verified`
        let (e3, _) = record_jawi_correction_v2(
            &tmp,
            "سكالورݢ",
            "سكلوارݢ",
            "sekeluarga",
            Some("user_c"),
            false,
        )
        .unwrap();
        assert_eq!(e3.status, "staged");
        assert!(lookup_learned_jawi_rumi(&tmp, "سكالورݢ").is_none());

        let promoted = verify_jawi_correction(&tmp, Some(e3.id), None, None).unwrap();
        assert_eq!(promoted.status, "verified");
        assert_eq!(lookup_learned_jawi_rumi(&tmp, "سكالورݢ").unwrap().1, "sekeluarga");

        // 5. Soft-delete rollback (`DELETE /v1/jawi-feedback`): removed from active list & decoder,
        //    but audit row remains in SQLite with `deleted_at IS NOT NULL`.
        let remaining = remove_jawi_correction(&tmp, "سكالورݢ").unwrap();
        assert_eq!(remaining, 2);
        assert!(lookup_learned_jawi_rumi(&tmp, "سكالورݢ").is_none());
        let conn2 = open_jawi_db(&tmp).unwrap();
        let deleted_audit_count: i64 = conn2
            .query_row(
                "SELECT COUNT(*) FROM jawi_corrections WHERE id = ?1 AND deleted_at IS NOT NULL",
                rusqlite::params![e3.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(deleted_audit_count, 1, "Soft-deleted audit row must remain in SQLite");
        drop(conn2);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_custody_audit_log_sha256_insert_and_query() {
        let tmp = std::env::temp_dir().join(format!("arkib_custody_test_{}", unix_now()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(memory_dir(&tmp)).unwrap();

        let in1 = b"Surat rasmi Arkib Negara Malaysia 1965";
        let out1 = b"hOCR + NER verified output";
        let e1 = record_custody_audit(
            &tmp,
            "anm_qc_officer",
            "/v1/idp/analyze",
            in1,
            out1,
            "arkib-idp-v2",
            "hocr+ner+omr",
            "ok",
        )
        .unwrap();
        assert_eq!(e1.input_sha256, sha256_hex(in1));
        assert_eq!(e1.output_sha256, sha256_hex(out1));
        assert_eq!(e1.input_sha256.len(), 64);
        assert_eq!(e1.output_sha256.len(), 64);

        let e2 = record_custody_audit(
            &tmp,
            "local_dev",
            "/v1/chat/completions",
            b"jawi_scan_bytes",
            b"Tulisan Jawi",
            "arkib-jawi-htr",
            "kraken_7.3+dbp_fst",
            "ok",
        )
        .unwrap();
        assert!(e2.id > e1.id);

        let all = list_custody_audit(&tmp, 50).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, e2.id); // newest first
        assert_eq!(all[1].id, e1.id);

        let limited = list_custody_audit(&tmp, 1).unwrap();
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].endpoint, "/v1/chat/completions");

        let _ = fs::remove_dir_all(&tmp);
    }
}
