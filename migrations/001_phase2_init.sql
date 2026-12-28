-- ArkibVision Phase 2: Pilot Scale Infrastructure Schema (PostgreSQL 16 + pgvector)
-- Idempotent initialization migration executed automatically on startup when ARKIB_DATABASE_URL is set.

CREATE EXTENSION IF NOT EXISTS vector;

-- 1. Archive Entities (replaces flat-file metadata.json across profiles/, locations/, documents/)
CREATE TABLE IF NOT EXISTS archive_entities (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    category TEXT NOT NULL,
    visibility TEXT NOT NULL DEFAULT 'restricted' CHECK (visibility IN ('public', 'restricted')),
    metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_archive_entities_category
    ON archive_entities (category);

CREATE INDEX IF NOT EXISTS idx_archive_entities_visibility
    ON archive_entities (visibility);

CREATE INDEX IF NOT EXISTS idx_archive_entities_metadata_gin
    ON archive_entities USING GIN (metadata);

-- 2. Biometric Vectors (replaces flat-file arkib_vectors.json)
-- Supports both 512-D MobileFaceNet (`mobilefacenet_512`) and 768-D CLIP (`clip_768` / `clip_vit_b32_768`)
-- in strictly separated typed vector columns with HNSW cosine indexes.
CREATE TABLE IF NOT EXISTS biometric_vectors (
    id TEXT PRIMARY KEY,
    entity_id TEXT NOT NULL REFERENCES archive_entities(id) ON DELETE CASCADE,
    model_name TEXT NOT NULL,
    dim INT NOT NULL CHECK (dim IN (512, 768)),
    filename TEXT NOT NULL DEFAULT '',
    crop_path TEXT NOT NULL DEFAULT '',
    embedding vector(512),
    embedding_768 vector(768),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_biometric_vector_dim CHECK (
        (dim = 512 AND embedding IS NOT NULL AND embedding_768 IS NULL)
        OR (dim = 768 AND embedding_768 IS NOT NULL AND embedding IS NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_biometric_vectors_entity_id
    ON biometric_vectors (entity_id);

CREATE INDEX IF NOT EXISTS idx_biometric_vectors_model_dim
    ON biometric_vectors (model_name, dim);

CREATE INDEX IF NOT EXISTS idx_biometric_vectors_hnsw_512
    ON biometric_vectors USING hnsw (embedding vector_cosine_ops)
    WHERE embedding IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_biometric_vectors_hnsw_768
    ON biometric_vectors USING hnsw (embedding_768 vector_cosine_ops)
    WHERE embedding_768 IS NOT NULL;

-- 3. Guest Face Audit Log (append-only SHA-256 hash-chained compliance ledger; replaces guest_face_audit.jsonl)
CREATE TABLE IF NOT EXISTS guest_face_audit_log (
    seq BIGSERIAL PRIMARY KEY,
    session_id TEXT NOT NULL,
    image_sha256 TEXT NOT NULL DEFAULT '',
    action TEXT NOT NULL,
    consent_version TEXT NOT NULL DEFAULT 'none',
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    prev_hash TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_guest_face_audit_session
    ON guest_face_audit_log (session_id);

CREATE INDEX IF NOT EXISTS idx_guest_face_audit_created
    ON guest_face_audit_log (created_at);
