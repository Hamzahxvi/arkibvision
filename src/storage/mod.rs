#![forbid(unsafe_code)]
#![allow(dead_code)]

//! Dual-Mode Storage Layer (`PostgreSQL + pgvector` with Transparent Flat-File JSON Fallback).
//!
//! - When `ARKIB_DATABASE_URL` is unset or empty, defaults transparently to `JsonStore`
//!   (`metadata.json`, `arkib_vectors.json`, `guest_face_audit.jsonl`) so offline/demo mode
//!   and all existing tests pass without requiring PostgreSQL.
//! - When `ARKIB_DATABASE_URL` is set, connects to PostgreSQL with connection pooling and runs
//!   idempotent startup migrations (`migrations/001_phase2_init.sql`).

pub mod json_store;
pub mod pg_store;

use crate::config::AppConfig;
use crate::orchestrator::{ChainedGuestFaceAuditRecord, GuestFaceAuditRecord};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

pub use json_store::JsonStore;
pub use pg_store::PgStore;

/// Embedded Phase 2 SQL migration script (also executed via `sqlx::migrate!("./migrations")`).
pub const PHASE2_INIT_MIGRATION_SQL: &str = include_str!("../../migrations/001_phase2_init.sql");

/// Normalized archival entity stored in `archive_entities` (replacing flat-file `metadata.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArchiveEntityRecord {
    pub id: String,
    pub name: String,
    pub category: String,   // "person" | "location" | "document"
    pub visibility: String, // "public" | "restricted"
    pub metadata: Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Enrolled biometric embedding stored in `biometric_vectors` (replacing `arkib_vectors.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BiometricVectorRecord {
    pub id: String,
    pub entity_id: String,
    pub identity_name: String,
    pub model_name: String, // "mobilefacenet_512" | "clip_768"
    pub dim: i32,           // 512 | 768
    pub filename: String,
    pub crop_path: String,
    pub embedding: Vec<f32>,
    pub created_at: DateTime<Utc>,
}

/// Cosine-similarity match returned by `search_biometric_vectors`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BiometricSearchHit {
    pub id: String,
    pub entity_id: String,
    pub identity_name: String,
    pub filename: String,
    pub crop_path: String,
    pub score: f32,
}

/// Aggregate row/record counts across the active storage backend.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StorageCounts {
    pub archive_entities: usize,
    pub biometric_vectors: usize,
    pub guest_face_audit_rows: usize,
}

/// Summary printed and returned by the idempotent `--migrate-from-json` CLI.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MigrationSummary {
    pub entities_upserted: usize,
    pub entities_total_pg: usize,
    pub vectors_upserted: usize,
    pub vectors_total_pg: usize,
    pub audit_rows_inserted: usize,
    pub audit_rows_skipped: usize,
    pub audit_rows_total_pg: usize,
    pub audit_chain_verified: usize,
    pub legacy_audit_rows_rechained: usize,
}

/// Fail-closed visibility mapper for PostgreSQL `archive_entities.visibility`.
/// Maps `"public"` or `"public_archive"` (case-insensitive) to `"public"`;
/// everything else defaults strictly to `"restricted"`.
pub fn normalize_db_visibility(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("public_archive") || s.eq_ignore_ascii_case("public") => {
            "public"
        }
        _ => "restricted",
    }
}

/// Deterministic primary key for `archive_entities` so upserts are strictly idempotent.
pub fn entity_id_for(category: &str, slug: &str) -> String {
    let cat = category.trim().to_ascii_lowercase();
    let clean_slug = slug.trim();
    format!("{cat}:{clean_slug}")
}

/// Normalizes encoder model labels into canonical Phase 2 database identifiers.
pub fn normalize_vector_model_name(raw_model: &str, dim: usize) -> String {
    let low = raw_model.trim().to_ascii_lowercase();
    if dim == 512 || low.contains("mobilefacenet") {
        "mobilefacenet_512".to_string()
    } else {
        "clip_768".to_string()
    }
}

/// Formats an `f32` embedding slice as a pgvector literal `"[0.1,0.2,...]"`.
pub fn format_pgvector_literal(vec: &[f32]) -> Result<String, String> {
    if vec.is_empty() {
        return Err("Cannot format empty embedding vector for pgvector".to_string());
    }
    let mut out = String::with_capacity(vec.len() * 12 + 2);
    out.push('[');
    for (idx, &val) in vec.iter().enumerate() {
        if !val.is_finite() {
            return Err(format!("Non-finite float at index {idx} in embedding vector"));
        }
        if idx > 0 {
            out.push(',');
        }
        use std::fmt::Write as _;
        let _ = write!(out, "{val}");
    }
    out.push(']');
    Ok(out)
}

/// Parses a pgvector text literal `"[0.1,0.2,...]"` back into `Vec<f32>`.
pub fn parse_pgvector_literal(raw: &str) -> Result<Vec<f32>, String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| format!("Invalid pgvector literal: {trimmed}"))?;
    if inner.trim().is_empty() {
        return Ok(Vec::new());
    }
    inner
        .split(',')
        .enumerate()
        .map(|(i, part)| {
            part.trim()
                .parse::<f32>()
                .map_err(|e| format!("Invalid float at index {i}: {e}"))
        })
        .collect()
}

/// Computes the exact SHA-256 hash-chained audit record with byte-for-byte parity
/// against `orchestrator::append_guest_face_audit` (`"GENESIS"` -> `prev_hash` -> `entry_hash`).
pub fn compute_chained_audit_record(
    prev_chained: Option<&ChainedGuestFaceAuditRecord>,
    rec: &GuestFaceAuditRecord,
) -> Result<ChainedGuestFaceAuditRecord, String> {
    let prev_hash = match prev_chained {
        None => "GENESIS".to_string(),
        Some(prev) => {
            let prev_json = serde_json::to_string(prev)
                .map_err(|e| format!("Failed serializing previous chained audit entry: {e}"))?;
            crate::forensics::sha256_bytes(prev_json.as_bytes())
        }
    };
    let canonical_payload = serde_json::to_string(rec)
        .map_err(|e| format!("Failed serializing canonical audit payload: {e}"))?;
    let entry_hash =
        crate::forensics::sha256_bytes(format!("{prev_hash}{canonical_payload}").as_bytes());
    Ok(ChainedGuestFaceAuditRecord {
        record: rec.clone(),
        prev_hash,
        entry_hash,
    })
}

/// Verifies an ordered sequence of `ChainedGuestFaceAuditRecord` entries using the exact
/// same SHA-256 chain rules as `orchestrator::verify_audit_log_chain`.
pub fn verify_chained_audit_records(
    entries: &[ChainedGuestFaceAuditRecord],
) -> Result<usize, String> {
    let mut prev: Option<&ChainedGuestFaceAuditRecord> = None;
    for (idx, entry) in entries.iter().enumerate() {
        let seq_no = idx + 1;
        let expected = compute_chained_audit_record(prev, &entry.record)?;
        if entry.prev_hash != expected.prev_hash {
            return Err(format!(
                "Entry {seq_no}: prev_hash mismatch (expected {}, found {})",
                expected.prev_hash, entry.prev_hash
            ));
        }
        if entry.entry_hash != expected.entry_hash {
            return Err(format!(
                "Entry {seq_no}: entry_hash mismatch (expected {}, found {})",
                expected.entry_hash, entry.entry_hash
            ));
        }
        prev = Some(entry);
    }
    Ok(entries.len())
}

/// Parses an RFC 3339 timestamp string or falls back to `Utc::now()`.
pub fn parse_rfc3339_or_now(raw: Option<&str>) -> DateTime<Utc> {
    raw.and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(Utc::now)
}

/// Dual-mode storage abstraction: transparently uses flat-file JSON when `ARKIB_DATABASE_URL`
/// is unset, or PostgreSQL + pgvector when configured.
#[derive(Clone)]
pub enum StorageBackend {
    Json(JsonStore),
    Postgres(PgStore),
}

impl StorageBackend {
    /// Creates the default local flat-file JSON storage backend (offline/demo mode).
    pub fn json_fallback(cfg: &AppConfig) -> Self {
        Self::Json(JsonStore::new(cfg))
    }

    /// Initializes the storage backend from the `ARKIB_DATABASE_URL` environment variable.
    /// Falls back transparently to flat-file JSON when unset or empty.
    pub async fn from_env(cfg: &AppConfig) -> Result<Self, String> {
        let db_url = std::env::var("ARKIB_DATABASE_URL").ok();
        Self::from_database_url(cfg, db_url.as_deref()).await
    }

    /// Initializes the storage backend from an explicit optional database URL.
    pub async fn from_database_url(
        cfg: &AppConfig,
        database_url: Option<&str>,
    ) -> Result<Self, String> {
        match database_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(url) => {
                let pg = PgStore::connect_and_migrate(url).await?;
                Ok(Self::Postgres(pg))
            }
            None => Ok(Self::Json(JsonStore::new(cfg))),
        }
    }

    /// Returns `"postgres"` or `"json_file"` for `/health` telemetry.
    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Postgres(_) => "postgres",
            Self::Json(_) => "json_file",
        }
    }

    pub fn is_postgres(&self) -> bool {
        matches!(self, Self::Postgres(_))
    }

    pub fn as_pg(&self) -> Option<&PgStore> {
        match self {
            Self::Postgres(pg) => Some(pg),
            Self::Json(_) => None,
        }
    }

    /// Checks live PostgreSQL connectivity (`SELECT 1`). Always `false` in JSON fallback mode.
    pub async fn pg_connected(&self) -> bool {
        match self {
            Self::Postgres(pg) => pg.ping().await,
            Self::Json(_) => false,
        }
    }

    pub async fn upsert_archive_entity(&self, entity: &ArchiveEntityRecord) -> Result<(), String> {
        match self {
            Self::Postgres(pg) => pg.upsert_archive_entity(entity).await,
            Self::Json(js) => js.upsert_archive_entity(entity),
        }
    }

    pub async fn get_archive_entity(
        &self,
        id: &str,
    ) -> Result<Option<ArchiveEntityRecord>, String> {
        match self {
            Self::Postgres(pg) => pg.get_archive_entity(id).await,
            Self::Json(js) => js.get_archive_entity(id),
        }
    }

    pub async fn list_archive_entities(
        &self,
        category: Option<&str>,
        public_only: bool,
    ) -> Result<Vec<ArchiveEntityRecord>, String> {
        match self {
            Self::Postgres(pg) => pg.list_archive_entities(category, public_only).await,
            Self::Json(js) => js.list_archive_entities(category, public_only),
        }
    }

    pub async fn upsert_biometric_vector(
        &self,
        record: &BiometricVectorRecord,
    ) -> Result<(), String> {
        match self {
            Self::Postgres(pg) => pg.upsert_biometric_vector(record).await,
            Self::Json(js) => js.upsert_biometric_vector(record),
        }
    }

    pub async fn search_biometric_vectors(
        &self,
        query: &[f32],
        model_name: &str,
        limit: usize,
    ) -> Result<Vec<BiometricSearchHit>, String> {
        match self {
            Self::Postgres(pg) => pg.search_biometric_vectors(query, model_name, limit).await,
            Self::Json(js) => js.search_biometric_vectors(query, model_name, limit),
        }
    }

    pub async fn append_guest_face_audit(
        &self,
        rec: &GuestFaceAuditRecord,
        image_sha256: &str,
    ) -> Result<ChainedGuestFaceAuditRecord, String> {
        match self {
            Self::Postgres(pg) => pg.append_guest_face_audit(rec, image_sha256).await,
            Self::Json(js) => js.append_guest_face_audit(rec),
        }
    }

    pub async fn verify_audit_chain(&self) -> Result<usize, String> {
        match self {
            Self::Postgres(pg) => pg.verify_pg_audit_chain().await,
            Self::Json(js) => js.verify_audit_chain(),
        }
    }

    pub async fn counts(&self) -> Result<StorageCounts, String> {
        match self {
            Self::Postgres(pg) => pg.counts().await,
            Self::Json(js) => js.counts(),
        }
    }
}

/// Validates that the embedded Phase 2 SQL migration script contains all required
/// Phase 2 extensions, tables, indexes, and constraints.
pub fn validate_phase2_migration_sql(sql: &str) -> Result<(), String> {
    let required_fragments = [
        "CREATE EXTENSION IF NOT EXISTS vector;",
        "CREATE TABLE IF NOT EXISTS archive_entities",
        "USING GIN (metadata)",
        "CREATE TABLE IF NOT EXISTS biometric_vectors",
        "REFERENCES archive_entities(id)",
        "embedding vector(512)",
        "embedding_768 vector(768)",
        "USING hnsw (embedding vector_cosine_ops)",
        "USING hnsw (embedding_768 vector_cosine_ops)",
        "CREATE TABLE IF NOT EXISTS guest_face_audit_log",
        "seq BIGSERIAL PRIMARY KEY",
        "prev_hash TEXT NOT NULL",
        "entry_hash TEXT NOT NULL",
    ];
    for frag in required_fragments {
        if !sql.contains(frag) {
            return Err(format!("Missing required SQL migration fragment: {frag}"));
        }
    }
    let open_parens = sql.chars().filter(|&c| c == '(').count();
    let close_parens = sql.chars().filter(|&c| c == ')').count();
    if open_parens != close_parens {
        return Err(format!(
            "Unbalanced parentheses in SQL migration ({open_parens} '(' vs {close_parens} ')')"
        ));
    }
    Ok(())
}

/// Helper for tests or CLI callers to verify an audit JSONL file path directly.
#[allow(dead_code)]
pub fn verify_json_audit_file(path: &Path) -> Result<usize, String> {
    crate::orchestrator::verify_audit_log_chain(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::append_guest_face_audit;

    fn mk_sample_audit(seq: usize, status: &str, decision: &str) -> GuestFaceAuditRecord {
        GuestFaceAuditRecord {
            reference: format!("AV-1228-{seq:04}"),
            guest_session_id: format!("gsess_test_{seq:04}"),
            role: "guest".to_string(),
            status: status.to_string(),
            confidence_band: "none".to_string(),
            timestamp: format!("2026-12-28T05:00:{seq:02}Z"),
            policy_decision: decision.to_string(),
            consent_granted: seq > 1,
            consent_version: if seq > 1 { "v1" } else { "none" }.to_string(),
        }
    }

    #[tokio::test]
    async fn test_json_fallback_is_default_when_database_url_unset() {
        let cfg = AppConfig::load();
        let backend = StorageBackend::from_database_url(&cfg, None)
            .await
            .expect("JSON fallback must initialize without PostgreSQL");
        assert_eq!(backend.backend_name(), "json_file");
        assert!(!backend.is_postgres());
        assert!(!backend.pg_connected().await);

        let backend_empty = StorageBackend::from_database_url(&cfg, Some("   "))
            .await
            .expect("Blank ARKIB_DATABASE_URL must fall back to json_file");
        assert_eq!(backend_empty.backend_name(), "json_file");
        assert!(!backend_empty.pg_connected().await);
    }

    #[test]
    fn test_phase2_sql_migration_syntax_and_required_objects() {
        validate_phase2_migration_sql(PHASE2_INIT_MIGRATION_SQL)
            .expect("migrations/001_phase2_init.sql must contain all valid Phase 2 DDL objects");

        // Verify pgvector literal roundtrip
        let sample = vec![0.125_f32, -0.5, 0.0, 1.0];
        let lit = format_pgvector_literal(&sample).unwrap();
        assert_eq!(lit, "[0.125,-0.5,0,1]");
        let parsed = parse_pgvector_literal(&lit).unwrap();
        assert_eq!(parsed, sample);
        assert!(format_pgvector_literal(&[f32::NAN]).is_err());
    }

    #[test]
    fn test_hash_chain_parity_between_jsonl_and_pg_chain_logic() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "arkib_phase2_chain_parity_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let recs = vec![
            mk_sample_audit(1, "CONSENT REQUIRED", "consent_required"),
            mk_sample_audit(2, "POSSIBLE MATCH", "suppressed_identity"),
            mk_sample_audit(3, "NO MATCH", "no_match"),
        ];

        // 1. Write via JSONL orchestrator path
        for rec in &recs {
            append_guest_face_audit(&tmp_dir, rec);
        }
        let jsonl_path = tmp_dir.join("guest_face_audit.jsonl");
        assert_eq!(verify_json_audit_file(&jsonl_path).unwrap(), 3);

        let jsonl_entries: Vec<ChainedGuestFaceAuditRecord> = std::fs::read_to_string(&jsonl_path)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();

        // 2. Compute via PG/shared hash-chain logic
        let mut pg_entries: Vec<ChainedGuestFaceAuditRecord> = Vec::new();
        for rec in &recs {
            let chained = compute_chained_audit_record(pg_entries.last(), rec).unwrap();
            pg_entries.push(chained);
        }

        // 3. Exact byte-for-byte hash parity on every entry
        assert_eq!(pg_entries.len(), jsonl_entries.len());
        assert_eq!(pg_entries[0].prev_hash, "GENESIS");
        for (a, b) in pg_entries.iter().zip(jsonl_entries.iter()) {
            assert_eq!(a.prev_hash, b.prev_hash, "prev_hash parity mismatch");
            assert_eq!(a.entry_hash, b.entry_hash, "entry_hash parity mismatch");
        }
        assert_eq!(verify_chained_audit_records(&pg_entries).unwrap(), 3);

        // 4. Tampering detection parity
        let mut tampered = pg_entries.clone();
        tampered[1].record.policy_decision = "tampered_action".to_string();
        assert!(verify_chained_audit_records(&tampered).is_err());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
