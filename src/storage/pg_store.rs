#![forbid(unsafe_code)]

//! PostgreSQL 16 + pgvector storage backend using `sqlx` connection pooling,
//! idempotent migrations, HNSW cosine vector search, and serialized SHA-256
//! hash-chained audit logging.

use crate::config::AppConfig;
use crate::orchestrator::{ChainedGuestFaceAuditRecord, GuestFaceAuditRecord};
use crate::storage::json_store::{
    load_flat_file_audit_records, load_flat_file_vectors, scan_flat_file_entities,
};
use crate::storage::{
    ArchiveEntityRecord, BiometricSearchHit, BiometricVectorRecord, MigrationSummary,
    StorageCounts, compute_chained_audit_record, format_pgvector_literal,
    normalize_db_visibility, normalize_vector_model_name, parse_rfc3339_or_now,
    verify_chained_audit_records,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::Row;
use sqlx::postgres::{PgPool, PgPoolOptions};
use std::collections::HashSet;
use std::time::Duration;

#[derive(Clone)]
pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    /// Connects to PostgreSQL using a connection pool and runs idempotent Phase 2 migrations.
    pub async fn connect_and_migrate(database_url: &str) -> Result<Self, String> {
        let max_conns: u32 = std::env::var("ARKIB_PG_MAX_CONNECTIONS")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(10)
            .clamp(2, 64);

        let pool = PgPoolOptions::new()
            .max_connections(max_conns)
            .acquire_timeout(Duration::from_secs(10))
            .connect(database_url)
            .await
            .map_err(|e| format!("PostgreSQL connection failed: {e}"))?;

        let store = Self { pool };
        store.run_migrations().await?;
        Ok(store)
    }

    /// Runs `migrations/001_phase2_init.sql` idempotently via `sqlx::migrate!`.
    pub async fn run_migrations(&self) -> Result<(), String> {
        sqlx::migrate!("./migrations")
            .run(&self.pool)
            .await
            .map_err(|e| format!("PostgreSQL migration failed: {e}"))?;
        Ok(())
    }

    /// Live health probe (`SELECT 1`).
    pub async fn ping(&self) -> bool {
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&self.pool)
            .await
            .is_ok()
    }

    pub async fn upsert_archive_entity(&self, entity: &ArchiveEntityRecord) -> Result<(), String> {
        let vis = normalize_db_visibility(Some(&entity.visibility));
        sqlx::query(
            r#"
            INSERT INTO archive_entities (id, name, category, visibility, metadata, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT (id) DO UPDATE SET
                name = EXCLUDED.name,
                category = EXCLUDED.category,
                visibility = EXCLUDED.visibility,
                metadata = EXCLUDED.metadata,
                updated_at = EXCLUDED.updated_at
            "#,
        )
        .bind(&entity.id)
        .bind(&entity.name)
        .bind(&entity.category)
        .bind(vis)
        .bind(&entity.metadata)
        .bind(entity.created_at)
        .bind(entity.updated_at)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("Failed upserting archive_entity '{}': {e}", entity.id))?;
        Ok(())
    }

    pub async fn get_archive_entity(
        &self,
        id: &str,
    ) -> Result<Option<ArchiveEntityRecord>, String> {
        let row = sqlx::query(
            r#"
            SELECT id, name, category, visibility, metadata, created_at, updated_at
            FROM archive_entities
            WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| format!("Failed querying archive_entity '{id}': {e}"))?;

        Ok(row.map(|r| ArchiveEntityRecord {
            id: r.get("id"),
            name: r.get("name"),
            category: r.get("category"),
            visibility: r.get("visibility"),
            metadata: r.get("metadata"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        }))
    }

    pub async fn list_archive_entities(
        &self,
        category: Option<&str>,
        public_only: bool,
    ) -> Result<Vec<ArchiveEntityRecord>, String> {
        let rows = match (category, public_only) {
            (Some(cat), true) => {
                sqlx::query(
                    r#"
                    SELECT id, name, category, visibility, metadata, created_at, updated_at
                    FROM archive_entities
                    WHERE category = $1 AND visibility = 'public'
                    ORDER BY id ASC
                    "#,
                )
                .bind(cat)
                .fetch_all(&self.pool)
                .await
            }
            (Some(cat), false) => {
                sqlx::query(
                    r#"
                    SELECT id, name, category, visibility, metadata, created_at, updated_at
                    FROM archive_entities
                    WHERE category = $1
                    ORDER BY id ASC
                    "#,
                )
                .bind(cat)
                .fetch_all(&self.pool)
                .await
            }
            (None, true) => {
                sqlx::query(
                    r#"
                    SELECT id, name, category, visibility, metadata, created_at, updated_at
                    FROM archive_entities
                    WHERE visibility = 'public'
                    ORDER BY id ASC
                    "#,
                )
                .fetch_all(&self.pool)
                .await
            }
            (None, false) => {
                sqlx::query(
                    r#"
                    SELECT id, name, category, visibility, metadata, created_at, updated_at
                    FROM archive_entities
                    ORDER BY id ASC
                    "#,
                )
                .fetch_all(&self.pool)
                .await
            }
        }
        .map_err(|e| format!("Failed listing archive_entities: {e}"))?;

        Ok(rows
            .into_iter()
            .map(|r| ArchiveEntityRecord {
                id: r.get("id"),
                name: r.get("name"),
                category: r.get("category"),
                visibility: r.get("visibility"),
                metadata: r.get("metadata"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn upsert_biometric_vector(
        &self,
        record: &BiometricVectorRecord,
    ) -> Result<(), String> {
        let dim = record.embedding.len();
        if dim != 512 && dim != 768 {
            return Err(format!(
                "Unsupported biometric vector dimension {dim} (expected 512 or 768)"
            ));
        }
        let vec_lit = format_pgvector_literal(&record.embedding)?;
        let model_name = normalize_vector_model_name(&record.model_name, dim);

        // Ensure parent archive_entities row exists to satisfy FK constraint cleanly (fail-closed restricted).
        sqlx::query(
            r#"
            INSERT INTO archive_entities (id, name, category, visibility, metadata, created_at, updated_at)
            VALUES ($1, $2, 'person', 'restricted', $3, $4, $4)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(&record.entity_id)
        .bind(&record.identity_name)
        .bind(json!({ "identity": record.identity_name }))
        .bind(record.created_at)
        .execute(&self.pool)
        .await
        .map_err(|e| format!("Failed ensuring parent entity '{}': {e}", record.entity_id))?;

        if dim == 512 {
            sqlx::query(
                r#"
                INSERT INTO biometric_vectors (id, entity_id, model_name, dim, filename, crop_path, embedding, embedding_768, created_at)
                VALUES ($1, $2, $3, 512, $4, $5, $6::text::vector, NULL, $7)
                ON CONFLICT (id) DO UPDATE SET
                    entity_id = EXCLUDED.entity_id,
                    model_name = EXCLUDED.model_name,
                    dim = 512,
                    filename = EXCLUDED.filename,
                    crop_path = EXCLUDED.crop_path,
                    embedding = EXCLUDED.embedding,
                    embedding_768 = NULL
                "#,
            )
            .bind(&record.id)
            .bind(&record.entity_id)
            .bind(&model_name)
            .bind(&record.filename)
            .bind(&record.crop_path)
            .bind(&vec_lit)
            .bind(record.created_at)
            .execute(&self.pool)
            .await
            .map_err(|e| format!("Failed upserting 512-D biometric_vector '{}': {e}", record.id))?;
        } else {
            sqlx::query(
                r#"
                INSERT INTO biometric_vectors (id, entity_id, model_name, dim, filename, crop_path, embedding, embedding_768, created_at)
                VALUES ($1, $2, $3, 768, $4, $5, NULL, $6::text::vector, $7)
                ON CONFLICT (id) DO UPDATE SET
                    entity_id = EXCLUDED.entity_id,
                    model_name = EXCLUDED.model_name,
                    dim = 768,
                    filename = EXCLUDED.filename,
                    crop_path = EXCLUDED.crop_path,
                    embedding = NULL,
                    embedding_768 = EXCLUDED.embedding_768
                "#,
            )
            .bind(&record.id)
            .bind(&record.entity_id)
            .bind(&model_name)
            .bind(&record.filename)
            .bind(&record.crop_path)
            .bind(&vec_lit)
            .bind(record.created_at)
            .execute(&self.pool)
            .await
            .map_err(|e| format!("Failed upserting 768-D biometric_vector '{}': {e}", record.id))?;
        }
        Ok(())
    }

    pub async fn search_biometric_vectors(
        &self,
        query: &[f32],
        model_name: &str,
        limit: usize,
    ) -> Result<Vec<BiometricSearchHit>, String> {
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let dim = query.len();
        if dim != 512 && dim != 768 {
            return Ok(Vec::new());
        }
        let vec_lit = format_pgvector_literal(query)?;
        let norm_model = normalize_vector_model_name(model_name, dim);
        let lim = limit.min(200) as i64;

        let rows = if dim == 512 {
            sqlx::query(
                r#"
                SELECT
                    bv.id,
                    bv.entity_id,
                    ae.name AS identity_name,
                    bv.filename,
                    bv.crop_path,
                    (1.0 - (bv.embedding <=> $1::text::vector))::real AS score
                FROM biometric_vectors bv
                JOIN archive_entities ae ON ae.id = bv.entity_id
                WHERE bv.dim = 512 AND bv.model_name = $2 AND bv.embedding IS NOT NULL
                ORDER BY bv.embedding <=> $1::text::vector ASC
                LIMIT $3
                "#,
            )
            .bind(&vec_lit)
            .bind(&norm_model)
            .bind(lim)
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(
                r#"
                SELECT
                    bv.id,
                    bv.entity_id,
                    ae.name AS identity_name,
                    bv.filename,
                    bv.crop_path,
                    (1.0 - (bv.embedding_768 <=> $1::text::vector))::real AS score
                FROM biometric_vectors bv
                JOIN archive_entities ae ON ae.id = bv.entity_id
                WHERE bv.dim = 768 AND bv.model_name = $2 AND bv.embedding_768 IS NOT NULL
                ORDER BY bv.embedding_768 <=> $1::text::vector ASC
                LIMIT $3
                "#,
            )
            .bind(&vec_lit)
            .bind(&norm_model)
            .bind(lim)
            .fetch_all(&self.pool)
            .await
        }
        .map_err(|e| format!("pgvector cosine search failed: {e}"))?;

        Ok(rows
            .into_iter()
            .map(|r| BiometricSearchHit {
                id: r.get("id"),
                entity_id: r.get("entity_id"),
                identity_name: r.get("identity_name"),
                filename: r.get("filename"),
                crop_path: r.get("crop_path"),
                score: r.get("score"),
            })
            .collect())
    }

    /// Appends a zero-PII guest face audit record inside a serialized PostgreSQL transaction
    /// (`LOCK TABLE guest_face_audit_log IN EXCLUSIVE MODE`), preserving exact SHA-256
    /// hash-chaining parity (`GENESIS` -> `prev_hash` -> `entry_hash`).
    pub async fn append_guest_face_audit(
        &self,
        rec: &GuestFaceAuditRecord,
        image_sha256: &str,
    ) -> Result<ChainedGuestFaceAuditRecord, String> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| format!("Failed starting audit transaction: {e}"))?;

        sqlx::query("LOCK TABLE guest_face_audit_log IN EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed acquiring audit table lock: {e}"))?;

        let prev_row = sqlx::query(
            r#"
            SELECT payload, prev_hash, entry_hash
            FROM guest_face_audit_log
            ORDER BY seq DESC
            LIMIT 1
            "#,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed reading tail audit row: {e}"))?;

        let prev_chained: Option<ChainedGuestFaceAuditRecord> = match prev_row {
            None => None,
            Some(row) => {
                let payload_val: Value = row.get("payload");
                let prev_rec: GuestFaceAuditRecord = serde_json::from_value(payload_val)
                    .map_err(|e| format!("Corrupt tail audit payload JSONB: {e}"))?;
                Some(ChainedGuestFaceAuditRecord {
                    record: prev_rec,
                    prev_hash: row.get("prev_hash"),
                    entry_hash: row.get("entry_hash"),
                })
            }
        };

        let chained = compute_chained_audit_record(prev_chained.as_ref(), rec)?;
        let payload_val = serde_json::to_value(&chained.record)
            .map_err(|e| format!("Failed converting audit record to JSONB: {e}"))?;
        let created_at: DateTime<Utc> = parse_rfc3339_or_now(Some(&rec.timestamp));

        sqlx::query(
            r#"
            INSERT INTO guest_face_audit_log
                (session_id, image_sha256, action, consent_version, payload, prev_hash, entry_hash, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            "#,
        )
        .bind(&rec.guest_session_id)
        .bind(image_sha256)
        .bind(&rec.policy_decision)
        .bind(&rec.consent_version)
        .bind(&payload_val)
        .bind(&chained.prev_hash)
        .bind(&chained.entry_hash)
        .bind(created_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed inserting guest_face_audit_log row: {e}"))?;

        tx.commit()
            .await
            .map_err(|e| format!("Failed committing audit transaction: {e}"))?;

        Ok(chained)
    }

    /// Verifies the entire `guest_face_audit_log` SHA-256 hash chain in PostgreSQL
    /// with full parity against `orchestrator::verify_audit_log_chain`.
    pub async fn verify_pg_audit_chain(&self) -> Result<usize, String> {
        let rows = sqlx::query(
            r#"
            SELECT seq, session_id, action, consent_version, payload, prev_hash, entry_hash
            FROM guest_face_audit_log
            ORDER BY seq ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| format!("Failed querying guest_face_audit_log for verification: {e}"))?;

        let mut chained_entries = Vec::with_capacity(rows.len());
        for row in rows {
            let seq: i64 = row.get("seq");
            let session_id: String = row.get("session_id");
            let action: String = row.get("action");
            let consent_version: String = row.get("consent_version");
            let payload_val: Value = row.get("payload");
            let prev_hash: String = row.get("prev_hash");
            let entry_hash: String = row.get("entry_hash");

            let rec: GuestFaceAuditRecord = serde_json::from_value(payload_val)
                .map_err(|e| format!("seq {seq}: invalid payload JSONB: {e}"))?;
            if session_id != rec.guest_session_id {
                return Err(format!(
                    "seq {seq}: session_id column mismatch ('{session_id}' vs '{}')",
                    rec.guest_session_id
                ));
            }
            if action != rec.policy_decision {
                return Err(format!(
                    "seq {seq}: action column mismatch ('{action}' vs '{}')",
                    rec.policy_decision
                ));
            }
            if consent_version != rec.consent_version {
                return Err(format!(
                    "seq {seq}: consent_version column mismatch ('{consent_version}' vs '{}')",
                    rec.consent_version
                ));
            }
            chained_entries.push(ChainedGuestFaceAuditRecord {
                record: rec,
                prev_hash,
                entry_hash,
            });
        }

        verify_chained_audit_records(&chained_entries)
    }

    pub async fn counts(&self) -> Result<StorageCounts, String> {
        let archive_entities: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM archive_entities")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| format!("Failed counting archive_entities: {e}"))?;
        let biometric_vectors: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM biometric_vectors")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| format!("Failed counting biometric_vectors: {e}"))?;
        let guest_face_audit_rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM guest_face_audit_log")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| format!("Failed counting guest_face_audit_log: {e}"))?;

        Ok(StorageCounts {
            archive_entities: archive_entities.max(0) as usize,
            biometric_vectors: biometric_vectors.max(0) as usize,
            guest_face_audit_rows: guest_face_audit_rows.max(0) as usize,
        })
    }

    /// Idempotently migrates existing flat-file stores (`metadata.json`, `arkib_vectors.json`,
    /// `guest_face_audit.jsonl`) into PostgreSQL and verifies row counts + audit hash chain.
    pub async fn migrate_from_json(&self, cfg: &AppConfig) -> Result<MigrationSummary, String> {
        // 1. Upsert all archive entities from profiles/, locations/, documents/
        let entities = scan_flat_file_entities(cfg)?;
        for entity in &entities {
            self.upsert_archive_entity(entity).await?;
        }

        // 2. Upsert all biometric vectors from arkib_vectors.json
        let vectors = load_flat_file_vectors(cfg)?;
        for vec_rec in &vectors {
            self.upsert_biometric_vector(vec_rec).await?;
        }

        // 3. Idempotently import guest_face_audit.jsonl into hash-chained guest_face_audit_log
        let base_data_dir = cfg.project_root.join("data");
        let (audit_records, legacy_audit_rows_rechained) =
            load_flat_file_audit_records(&base_data_dir)?;

        let mut audit_rows_inserted = 0usize;
        let mut audit_rows_skipped = 0usize;

        if !audit_records.is_empty() {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|e| format!("Failed starting migration audit transaction: {e}"))?;

            sqlx::query("LOCK TABLE guest_face_audit_log IN EXCLUSIVE MODE")
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed locking guest_face_audit_log: {e}"))?;

            let existing_rows = sqlx::query(
                r#"
                SELECT payload, prev_hash, entry_hash
                FROM guest_face_audit_log
                ORDER BY seq ASC
                "#,
            )
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| format!("Failed reading existing audit rows: {e}"))?;

            let mut existing_keys: HashSet<(String, String, String)> =
                HashSet::with_capacity(existing_rows.len());
            let mut prev_chained: Option<ChainedGuestFaceAuditRecord> = None;

            for row in existing_rows {
                let payload_val: Value = row.get("payload");
                let rec: GuestFaceAuditRecord = serde_json::from_value(payload_val)
                    .map_err(|e| format!("Corrupt existing audit payload JSONB: {e}"))?;
                existing_keys.insert((
                    rec.reference.clone(),
                    rec.guest_session_id.clone(),
                    rec.timestamp.clone(),
                ));
                prev_chained = Some(ChainedGuestFaceAuditRecord {
                    record: rec,
                    prev_hash: row.get("prev_hash"),
                    entry_hash: row.get("entry_hash"),
                });
            }

            for rec in &audit_records {
                let key = (
                    rec.reference.clone(),
                    rec.guest_session_id.clone(),
                    rec.timestamp.clone(),
                );
                if existing_keys.contains(&key) {
                    audit_rows_skipped += 1;
                    continue;
                }
                let chained = compute_chained_audit_record(prev_chained.as_ref(), rec)?;
                let payload_val = serde_json::to_value(&chained.record)
                    .map_err(|e| format!("Failed converting audit record to JSONB: {e}"))?;
                let created_at = parse_rfc3339_or_now(Some(&rec.timestamp));

                sqlx::query(
                    r#"
                    INSERT INTO guest_face_audit_log
                        (session_id, image_sha256, action, consent_version, payload, prev_hash, entry_hash, created_at)
                    VALUES ($1, '', $2, $3, $4, $5, $6, $7)
                    "#,
                )
                .bind(&rec.guest_session_id)
                .bind(&rec.policy_decision)
                .bind(&rec.consent_version)
                .bind(&payload_val)
                .bind(&chained.prev_hash)
                .bind(&chained.entry_hash)
                .bind(created_at)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed inserting migrated audit row: {e}"))?;

                existing_keys.insert(key);
                prev_chained = Some(chained);
                audit_rows_inserted += 1;
            }

            tx.commit()
                .await
                .map_err(|e| format!("Failed committing migration audit transaction: {e}"))?;
        }

        // 4. Verify integrity & totals
        let audit_chain_verified = self.verify_pg_audit_chain().await?;
        let totals = self.counts().await?;

        Ok(MigrationSummary {
            entities_upserted: entities.len(),
            entities_total_pg: totals.archive_entities,
            vectors_upserted: vectors.len(),
            vectors_total_pg: totals.biometric_vectors,
            audit_rows_inserted,
            audit_rows_skipped,
            audit_rows_total_pg: totals.guest_face_audit_rows,
            audit_chain_verified,
            legacy_audit_rows_rechained,
        })
    }
}
