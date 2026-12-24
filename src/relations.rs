#![forbid(unsafe_code)]

//! Lightweight, additive archival relationship graph (`entity_relations`) and
//! idempotent Merdeka 1957 Malaysian historical seed data.
//!
//! - Persistent SQLite WAL table `entity_relations` supporting bidirectional links across
//!   `person`, `document`, `place`, `event`, and `metadata` entities.
//! - Fail-closed Guest Mode enforcement: any link whose own `visibility`, `source`, or `target`
//!   is not `public_archive` is strictly excluded from Guest queries.
//! - Additive-only idempotent seeding: never deletes or overwrites any existing Enrolled People,
//!   Locations, Documents, or Relations.

use crate::archives::{load_document, load_location, save_document, save_location};
use crate::config::AppConfig;
use crate::metadata::{normalize_guest_visibility, profile_slug};
use chrono::Utc;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Supported entity types in the archival relationship graph.
pub const VALID_ENTITY_TYPES: [&str; 5] = ["person", "document", "place", "event", "metadata"];

/// Persistent bidirectional link record stored in `entity_relations`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntityRelation {
    pub id: String,
    pub source_type: String,
    pub source_id: String,
    pub relation: String,
    pub target_type: String,
    pub target_id: String,
    pub label: String,
    pub visibility: String,
    pub note: String,
}

/// Resolved peer returned from a bidirectional lookup on `(entity_type, entity_id)`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedRelation {
    pub id: String,
    pub direction: String, // "outgoing" | "incoming"
    pub relation: String,
    pub peer_type: String,
    pub peer_id: String,
    pub peer_name: String,
    pub label: String,
    pub visibility: String,
    pub note: String,
}

/// Resolved entity reference used for graph queries and natural-language lookups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityRef {
    pub entity_type: String,
    pub entity_id: String,
    pub display_name: String,
    pub visibility: String,
    pub summary: String,
}

/// Normalizes an entity type string into one of `person`, `document`, `place`, `event`, `metadata`.
pub fn normalize_entity_type(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "person" | "people" | "profile" | "individual" => "person".to_string(),
        "document" | "doc" | "record" | "agreement" => "document".to_string(),
        "place" | "location" | "site" | "venue" => "place".to_string(),
        "event" | "ceremony" | "milestone" => "event".to_string(),
        "metadata" | "tag" | "date" => "metadata".to_string(),
        other => other.to_string(),
    }
}

/// Computes the SQLite database path for `entity_relations` alongside `profiles/` so both
/// production (`data/processed/entity_relations.db`) and isolated unit tests stay cleanly scoped.
pub fn relations_db_path(cfg: &AppConfig) -> PathBuf {
    cfg.profile_dir
        .parent()
        .unwrap_or(&cfg.project_root)
        .join("entity_relations.db")
}

/// Opens (and initializes if needed) the persistent `entity_relations` SQLite WAL database.
pub fn open_relations_db(cfg: &AppConfig) -> Result<Connection, String> {
    let db_path = relations_db_path(cfg);
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating relations dir {}: {e}", parent.display()))?;
    }
    let conn = Connection::open(&db_path)
        .map_err(|e| format!("Failed opening relations DB {}: {e}", db_path.display()))?;

    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA busy_timeout=5000;
         CREATE TABLE IF NOT EXISTS entity_relations (
             id          TEXT PRIMARY KEY,
             source_type TEXT NOT NULL,
             source_id   TEXT NOT NULL,
             relation    TEXT NOT NULL,
             target_type TEXT NOT NULL,
             target_id   TEXT NOT NULL,
             label       TEXT NOT NULL DEFAULT '',
             visibility  TEXT NOT NULL DEFAULT 'restricted',
             note        TEXT NOT NULL DEFAULT '',
             created_at  TEXT NOT NULL,
             UNIQUE(source_type, source_id, relation, target_type, target_id)
         );
         CREATE INDEX IF NOT EXISTS idx_entity_relations_source
             ON entity_relations(source_type, source_id);
         CREATE INDEX IF NOT EXISTS idx_entity_relations_target
             ON entity_relations(target_type, target_id);
         CREATE INDEX IF NOT EXISTS idx_entity_relations_visibility
             ON entity_relations(visibility);",
    )
    .map_err(|e| format!("Failed initializing entity_relations schema: {e}"))?;

    Ok(conn)
}

/// Deterministic, idempotent relation ID derived from `(source_type, source_id, relation, target_type, target_id)`.
pub fn make_relation_id(
    source_type: &str,
    source_id: &str,
    relation: &str,
    target_type: &str,
    target_id: &str,
) -> String {
    let st = normalize_entity_type(source_type);
    let tt = normalize_entity_type(target_type);
    let rel = profile_slug(relation).to_ascii_lowercase();
    format!("{st}:{source_id}__{rel}__{tt}:{target_id}")
}

/// Idempotently inserts a link into `entity_relations` (ADD ONLY — never overwrites an existing link).
/// Returns `Ok(true)` if inserted, `Ok(false)` if already present.
pub fn upsert_relation_if_absent(cfg: &AppConfig, rel: &EntityRelation) -> Result<bool, String> {
    let conn = open_relations_db(cfg)?;
    let st = normalize_entity_type(&rel.source_type);
    let tt = normalize_entity_type(&rel.target_type);
    if !VALID_ENTITY_TYPES.contains(&st.as_str()) {
        return Err(format!("Unsupported source_type '{}'", rel.source_type));
    }
    if !VALID_ENTITY_TYPES.contains(&tt.as_str()) {
        return Err(format!("Unsupported target_type '{}'", rel.target_type));
    }
    let vis = normalize_guest_visibility(Some(&rel.visibility));
    let id = if rel.id.trim().is_empty() {
        make_relation_id(&st, &rel.source_id, &rel.relation, &tt, &rel.target_id)
    } else {
        rel.id.trim().to_string()
    };
    let now = Utc::now().to_rfc3339();
    let changed = conn
        .execute(
            "INSERT OR IGNORE INTO entity_relations
             (id, source_type, source_id, relation, target_type, target_id, label, visibility, note, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                st,
                rel.source_id.trim(),
                rel.relation.trim().to_ascii_lowercase(),
                tt,
                rel.target_id.trim(),
                rel.label.trim(),
                vis,
                rel.note.trim(),
                now
            ],
        )
        .map_err(|e| format!("Failed inserting entity relation: {e}"))?;
    Ok(changed > 0)
}

/// Checks live entity visibility on disk (fail-closed: defaults to `"restricted"` unless explicitly `"public_archive"`).
pub fn resolve_entity_visibility(cfg: &AppConfig, entity_type: &str, entity_id: &str) -> &'static str {
    let et = normalize_entity_type(entity_type);
    match et.as_str() {
        "person" => {
            let meta_path = cfg.profile_dir.join(entity_id).join("metadata.json");
            let raw_vis = fs::read_to_string(&meta_path)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| {
                    v.get("guest_visibility")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            normalize_guest_visibility(raw_vis.as_deref())
        }
        "place" => {
            let raw_vis = load_location(cfg, entity_id).and_then(|v| {
                v.get("guest_visibility")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
            normalize_guest_visibility(raw_vis.as_deref())
        }
        "document" | "event" => {
            let raw_vis = load_document(cfg, entity_id).and_then(|v| {
                v.get("guest_visibility")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
            normalize_guest_visibility(raw_vis.as_deref())
        }
        // Metadata tags inherit visibility from the link itself (checked separately).
        "metadata" => "public_archive",
        _ => "restricted",
    }
}

/// Resolves a human-readable display name for an entity from disk, falling back to `fallback_label` or `entity_id`.
pub fn resolve_entity_display_name(
    cfg: &AppConfig,
    entity_type: &str,
    entity_id: &str,
    fallback_label: &str,
) -> String {
    let et = normalize_entity_type(entity_type);
    match et.as_str() {
        "person" => {
            let meta_path = cfg.profile_dir.join(entity_id).join("metadata.json");
            if let Ok(s) = fs::read_to_string(&meta_path)
                && let Ok(v) = serde_json::from_str::<Value>(&s)
                && let Some(name) = v.get("identity").and_then(Value::as_str)
                && !name.trim().is_empty()
            {
                return name.trim().to_string();
            }
        }
        "place" => {
            if let Some(loc) = load_location(cfg, entity_id)
                && let Some(name) = loc.get("name").and_then(Value::as_str)
                && !name.trim().is_empty()
            {
                return name.trim().to_string();
            }
        }
        "document" | "event" => {
            if let Some(doc) = load_document(cfg, entity_id)
                && let Some(title) = doc
                    .get("title")
                    .or_else(|| doc.get("name"))
                    .and_then(Value::as_str)
                && !title.trim().is_empty()
            {
                return title.trim().to_string();
            }
        }
        _ => {}
    }
    if !fallback_label.trim().is_empty() {
        fallback_label.trim().to_string()
    } else {
        entity_id.replace('_', " ")
    }
}

/// Fail-closed check: returns `true` iff the link is authorized for the given caller.
/// For Guest (`include_restricted == false`), the link itself AND BOTH its `source` and `target`
/// endpoints MUST resolve to `"public_archive"`.
pub fn is_relation_authorized(cfg: &AppConfig, rel: &EntityRelation, include_restricted: bool) -> bool {
    if include_restricted {
        return true;
    }
    if normalize_guest_visibility(Some(&rel.visibility)) != "public_archive" {
        return false;
    }
    let src_vis = resolve_entity_visibility(cfg, &rel.source_type, &rel.source_id);
    if src_vis != "public_archive" {
        return false;
    }
    let tgt_vis = resolve_entity_visibility(cfg, &rel.target_type, &rel.target_id);
    tgt_vis == "public_archive"
}

fn row_to_relation(row: &rusqlite::Row<'_>) -> rusqlite::Result<EntityRelation> {
    Ok(EntityRelation {
        id: row.get(0)?,
        source_type: row.get(1)?,
        source_id: row.get(2)?,
        relation: row.get(3)?,
        target_type: row.get(4)?,
        target_id: row.get(5)?,
        label: row.get(6)?,
        visibility: row.get(7)?,
        note: row.get(8)?,
    })
}

/// Opens an existing `entity_relations` SQLite database strictly in read-only mode so read queries
/// (`get_related_entities`) never execute DDL or contend for a WAL write lock.
/// Returns `Ok(None)` when the database file has not been created yet.
pub fn open_relations_db_readonly(cfg: &AppConfig) -> Result<Option<Connection>, String> {
    let db_path = relations_db_path(cfg);
    if !db_path.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("Failed opening relations DB read-only {}: {e}", db_path.display()))?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
    Ok(Some(conn))
}

/// Returns all bidirectional links connected to `(entity_type, entity_id)`, strictly filtered
/// by fail-closed Guest visibility when `include_restricted == false`.
pub fn get_related_entities(
    cfg: &AppConfig,
    entity_type: &str,
    entity_id: &str,
    include_restricted: bool,
) -> Vec<ResolvedRelation> {
    let Ok(Some(conn)) = open_relations_db_readonly(cfg) else {
        return Vec::new();
    };
    let et = normalize_entity_type(entity_type);
    let eid = entity_id.trim();
    if eid.is_empty() {
        return Vec::new();
    }

    // If querying a restricted entity in Guest mode, fail closed immediately.
    if !include_restricted && resolve_entity_visibility(cfg, &et, eid) != "public_archive" {
        return Vec::new();
    }

    let mut stmt = match conn.prepare(
        "SELECT id, source_type, source_id, relation, target_type, target_id, label, visibility, note
         FROM entity_relations
         WHERE (source_type = ?1 AND source_id = ?2)
            OR (target_type = ?1 AND target_id = ?2)
         ORDER BY rowid ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows: Vec<EntityRelation> = stmt
        .query_map(params![et, eid], row_to_relation)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .collect();

    let mut out = Vec::new();
    let mut seen_peers: HashSet<(String, String, String)> = HashSet::new();

    for rel in rows {
        if !is_relation_authorized(cfg, &rel, include_restricted) {
            continue;
        }
        let is_outgoing = rel.source_type == et && rel.source_id == eid;
        let (peer_type, peer_id, direction) = if is_outgoing {
            (rel.target_type.clone(), rel.target_id.clone(), "outgoing".to_string())
        } else {
            (rel.source_type.clone(), rel.source_id.clone(), "incoming".to_string())
        };

        let dedup_key = (peer_type.clone(), peer_id.clone(), rel.relation.clone());
        if !seen_peers.insert(dedup_key) {
            continue;
        }

        let peer_name = resolve_entity_display_name(
            cfg,
            &peer_type,
            &peer_id,
            if is_outgoing { &rel.label } else { "" },
        );

        out.push(ResolvedRelation {
            id: rel.id,
            direction,
            relation: rel.relation,
            peer_type,
            peer_id,
            peer_name,
            label: rel.label,
            visibility: rel.visibility,
            note: rel.note,
        });
    }

    out
}

/// Finds direct or 2-hop connections between two entities `(type_a, id_a)` and `(type_b, id_b)`,
/// strictly honoring fail-closed Guest visibility when `include_restricted == false`.
pub fn find_connection_between(
    cfg: &AppConfig,
    type_a: &str,
    id_a: &str,
    type_b: &str,
    id_b: &str,
    include_restricted: bool,
) -> (Vec<ResolvedRelation>, Vec<(ResolvedRelation, ResolvedRelation)>) {
    let links_a = get_related_entities(cfg, type_a, id_a, include_restricted);
    let tb = normalize_entity_type(type_b);

    let direct: Vec<ResolvedRelation> = links_a
        .iter()
        .filter(|r| r.peer_type == tb && r.peer_id == id_b)
        .cloned()
        .collect();
    if !direct.is_empty() {
        return (direct, Vec::new());
    }

    // 2-hop shared intermediaries (e.g., Person A -> Document -> Place B)
    let links_b = get_related_entities(cfg, type_b, id_b, include_restricted);
    let map_b: HashMap<(String, String), ResolvedRelation> = links_b
        .into_iter()
        .map(|r| ((r.peer_type.clone(), r.peer_id.clone()), r))
        .collect();

    let mut two_hop = Vec::new();
    for la in links_a {
        if let Some(lb) = map_b.get(&(la.peer_type.clone(), la.peer_id.clone())) {
            two_hop.push((la, lb.clone()));
        }
    }
    (Vec::new(), two_hop)
}

/// Human-readable bilingual label for a relation predicate + direction.
pub fn humanize_relation(relation: &str, direction: &str, is_en: bool) -> &'static str {
    match (relation, direction, is_en) {
        ("colleague_of", _, true) => "colleague / delegation peer",
        ("colleague_of", _, false) => "rakan sejawatan / delegasi",
        ("proclaimed_independence_at", "outgoing", true) => "proclaimed independence at",
        ("proclaimed_independence_at", "outgoing", false) => "mengisytiharkan kemerdekaan di",
        ("proclaimed_independence_at", "incoming", true) => "site of independence proclamation by",
        ("proclaimed_independence_at", "incoming", false) => "lokasi pengisytiharan kemerdekaan oleh",
        ("signed_agreement_at", "outgoing", true) => "signed agreement at",
        ("signed_agreement_at", "outgoing", false) => "menandatangani perjanjian di",
        ("signed_agreement_at", "incoming", true) => "agreement signing venue for",
        ("signed_agreement_at", "incoming", false) => "lokasi pemeteraian perjanjian oleh",
        ("signed", "outgoing", true) => "signed",
        ("signed", "outgoing", false) => "menandatangani",
        ("signed", "incoming", true) => "signed by",
        ("signed", "incoming", false) => "ditandatangani oleh",
        ("delivered", "outgoing", true) => "delivered",
        ("delivered", "outgoing", false) => "menyampaikan",
        ("delivered", "incoming", true) => "delivered by",
        ("delivered", "incoming", false) => "disampaikan oleh",
        ("signed_at", "outgoing", true) => "signed at",
        ("signed_at", "outgoing", false) => "ditandatangani di",
        ("signed_at", "incoming", true) => "site where signed",
        ("signed_at", "incoming", false) => "lokasi pemeteraian",
        ("held_at", "outgoing", true) => "held at",
        ("held_at", "outgoing", false) => "diadakan di",
        ("held_at", "incoming", true) => "venue for",
        ("held_at", "incoming", false) => "lokasi bagi",
        ("created_on", _, true) => "created on",
        ("created_on", _, false) => "dicipta pada",
        ("date", _, true) => "date",
        ("date", _, false) => "tarikh",
        ("located_in", "outgoing", true) => "located in",
        ("located_in", "outgoing", false) => "terletak di",
        ("located_in", "incoming", true) => "location of",
        ("located_in", "incoming", false) => "lokasi bagi",
        ("references", "outgoing", true) => "references / preserves",
        ("references", "outgoing", false) => "merujuk / memelihara",
        ("references", "incoming", true) => "referenced by",
        ("references", "incoming", false) => "dirujuk oleh",
        (_, _, true) => "associated with",
        (_, _, false) => "berkaitan dengan",
    }
}

/// Formats a concise **`Related Records`** / **`Rekod Berkaitan`** Markdown section grouped cleanly
/// by type (`People`, `Places`, `Documents & Events`), showing only authorized links for Guest vs. Staff.
/// Returns an empty string if there are no authorized links for this entity.
pub fn format_related_records_section(
    cfg: &AppConfig,
    entity_type: &str,
    entity_id: &str,
    include_restricted: bool,
    is_en: bool,
) -> String {
    let links = get_related_entities(cfg, entity_type, entity_id, include_restricted);
    if links.is_empty() {
        return String::new();
    }

    let mut people: Vec<&ResolvedRelation> = Vec::new();
    let mut places: Vec<&ResolvedRelation> = Vec::new();
    let mut docs_events: Vec<&ResolvedRelation> = Vec::new();
    let mut dates_meta: Vec<&ResolvedRelation> = Vec::new();

    for l in &links {
        match l.peer_type.as_str() {
            "person" => people.push(l),
            "place" => places.push(l),
            "document" | "event" => docs_events.push(l),
            "metadata" => dates_meta.push(l),
            _ => docs_events.push(l),
        }
    }

    let mut out = if is_en {
        "\n**Related Records**\n".to_string()
    } else {
        "\n**Rekod Berkaitan**\n".to_string()
    };

    let push_group = |buf: &mut String, heading: &str, items: &[&ResolvedRelation]| {
        if items.is_empty() {
            return;
        }
        buf.push_str(&format!("- **{heading}:**\n"));
        for item in items {
            let rel_lbl = humanize_relation(&item.relation, &item.direction, is_en);
            if item.note.trim().is_empty() {
                buf.push_str(&format!("  - **{}** *({rel_lbl})*\n", item.peer_name));
            } else {
                buf.push_str(&format!(
                    "  - **{}** *({rel_lbl})* — {}\n",
                    item.peer_name, item.note
                ));
            }
        }
    };

    push_group(&mut out, if is_en { "People" } else { "Tokoh / Individu" }, &people);
    push_group(&mut out, if is_en { "Places" } else { "Lokasi" }, &places);
    push_group(
        &mut out,
        if is_en { "Documents & Events" } else { "Dokumen & Peristiwa" },
        &docs_events,
    );
    push_group(
        &mut out,
        if is_en { "Dates & Metadata" } else { "Tarikh & Metadata" },
        &dates_meta,
    );

    out
}

/// Lists all searchable entities (People, Places, Documents/Events) authorized for the caller.
pub fn list_authorized_entities(cfg: &AppConfig, include_restricted: bool) -> Vec<EntityRef> {
    let mut out = Vec::new();

    // 1. People
    if let Ok(entries) = fs::read_dir(&cfg.profile_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let Some(slug) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let meta_path = p.join("metadata.json");
            if let Ok(raw) = fs::read_to_string(&meta_path)
                && let Ok(v) = serde_json::from_str::<Value>(&raw)
            {
                let vis = normalize_guest_visibility(
                    v.get("guest_visibility").and_then(Value::as_str),
                );
                if !include_restricted && vis != "public_archive" {
                    continue;
                }
                let name = v
                    .get("identity")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(slug)
                    .to_string();
                let summary = v
                    .get("notes")
                    .or_else(|| v.get("description"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                out.push(EntityRef {
                    entity_type: "person".to_string(),
                    entity_id: slug.to_string(),
                    display_name: name,
                    visibility: vis.to_string(),
                    summary,
                });
            }
        }
    }

    // 2. Places
    for loc in crate::archives::list_locations(cfg) {
        let vis = normalize_guest_visibility(loc.get("guest_visibility").and_then(Value::as_str));
        if !include_restricted && vis != "public_archive" {
            continue;
        }
        let slug = loc
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let name = loc
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&slug)
            .trim()
            .to_string();
        if slug.is_empty() || name.is_empty() {
            continue;
        }
        let summary = loc
            .get("historical_significance")
            .or_else(|| loc.get("description"))
            .or_else(|| loc.get("notes"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        out.push(EntityRef {
            entity_type: "place".to_string(),
            entity_id: slug,
            display_name: name,
            visibility: vis.to_string(),
            summary,
        });
    }

    // 3. Documents & Events
    for doc in crate::archives::list_documents(cfg) {
        let vis = normalize_guest_visibility(doc.get("guest_visibility").and_then(Value::as_str));
        if !include_restricted && vis != "public_archive" {
            continue;
        }
        let slug = doc
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let title = doc
            .get("title")
            .or_else(|| doc.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(&slug)
            .trim()
            .to_string();
        if slug.is_empty() || title.is_empty() {
            continue;
        }
        let summary = doc
            .get("summary")
            .or_else(|| doc.get("notes"))
            .or_else(|| doc.get("subject"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        out.push(EntityRef {
            entity_type: "document".to_string(),
            entity_id: slug,
            display_name: title,
            visibility: vis.to_string(),
            summary,
        });
    }

    out
}

/// Generates concise normalized aliases for an entity name so natural queries like
/// `"Tunku Abdul Rahman"`, `"Stadium Merdeka"`, `"Independence Agreement"`, or `"Arkib Negara"`
/// match their full canonical records cleanly.
pub fn entity_match_aliases(display_name: &str) -> Vec<String> {
    let low = display_name.trim().to_ascii_lowercase();
    let mut aliases = vec![low.clone()];
    // Strip parenthetical date/qualifier: "Independence Agreement (18 February 1956)" -> "independence agreement"
    if let Some(idx) = low.find('(') {
        let before = low[..idx].trim();
        if before.len() >= 4 {
            aliases.push(before.to_string());
        }
    }
    // Strip city suffix after comma: "Stadium Merdeka, Kuala Lumpur" -> "stadium merdeka"
    if let Some(idx) = low.find(',') {
        let before = low[..idx].trim();
        if before.len() >= 4 {
            aliases.push(before.to_string());
        }
    }
    // Well-known short forms for Merdeka 1957 historical figures
    if low.contains("tunku abdul rahman") {
        aliases.push("tunku abdul rahman".to_string());
    }
    if low.contains("tun abdul razak") {
        aliases.push("tun abdul razak".to_string());
        aliases.push("abdul razak hussein".to_string());
    }
    if low.contains("tun h.s. lee") || low.contains("h.s. lee") {
        aliases.push("tun h.s. lee".to_string());
        aliases.push("tun hs lee".to_string());
        aliases.push("h.s. lee".to_string());
        aliases.push("hs lee".to_string());
    }
    if low.contains("formation of arkib negara malaysia") {
        aliases.push("arkib negara malaysia".to_string());
        aliases.push("formation of arkib negara".to_string());
        aliases.push("penubuhan arkib negara malaysia".to_string());
        aliases.push("penubuhan arkib negara".to_string());
    }
    if low.contains("federation of malaya agreement") {
        aliases.push("perjanjian persekutuan tanah melayu".to_string());
        aliases.push("perjanjian persekutuan".to_string());
    }
    if low.contains("independence agreement") {
        aliases.push("perjanjian kemerdekaan".to_string());
    }
    if low.contains("proclamation of independence") {
        aliases.push("pemasyhuran kemerdekaan".to_string());
    }
    if low.contains("padang kelab selangor") {
        aliases.push("dataran merdeka".to_string());
    }
    aliases.sort_by(|a, b| b.len().cmp(&a.len()));
    aliases.dedup();
    aliases
}

/// Matches all authorized entities mentioned inside `text`, ordered by longest alias match first.
pub fn extract_mentioned_entities(
    cfg: &AppConfig,
    text: &str,
    include_restricted: bool,
) -> Vec<EntityRef> {
    let low = text.trim().to_ascii_lowercase();
    if low.len() < 3 {
        return Vec::new();
    }
    let entities = list_authorized_entities(cfg, include_restricted);
    let mut scored: Vec<(usize, usize, EntityRef)> = Vec::new();
    for ent in entities {
        for alias in entity_match_aliases(&ent.display_name) {
            if alias.len() >= 4 && let Some(pos) = low.find(&alias) {
                scored.push((alias.len(), pos, ent));
                break;
            }
        }
    }
    // Sort by longest match first, then earliest position in prompt
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut out = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for (_, _, ent) in scored {
        if seen.insert((ent.entity_type.clone(), ent.entity_id.clone())) {
            out.push(ent);
        }
    }
    out
}

// ─── Idempotent Production Seed: Merdeka 1957 Historical Cluster (ADD ONLY) ───

fn profile_exists_by_slug_or_name(profile_dir: &Path, slug: &str, identity: &str) -> bool {
    if profile_dir.join(slug).join("metadata.json").is_file() {
        return true;
    }
    if let Ok(entries) = fs::read_dir(profile_dir) {
        for entry in entries.flatten() {
            let meta_path = entry.path().join("metadata.json");
            if let Ok(raw) = fs::read_to_string(&meta_path)
                && let Ok(v) = serde_json::from_str::<Value>(&raw)
                && let Some(existing_id) = v.get("identity").and_then(Value::as_str)
                && existing_id.trim().eq_ignore_ascii_case(identity.trim())
            {
                return true;
            }
        }
    }
    false
}

fn seed_person_if_absent(
    cfg: &AppConfig,
    identity: &str,
    description: &str,
    notes: &str,
    public_details: &[(&str, &str)],
) -> String {
    let slug = profile_slug(identity);
    if profile_exists_by_slug_or_name(&cfg.profile_dir, &slug, identity) {
        return slug;
    }
    let dir = cfg.profile_dir.join(&slug);
    let _ = fs::create_dir_all(dir.join("images"));

    let mut other_details = Map::new();
    for (k, v) in public_details {
        other_details.insert(
            (*k).to_string(),
            json!({ "value": *v, "visibility": "public" }),
        );
    }

    let meta = json!({
        "identity": identity,
        "guest_visibility": "public_archive",
        "group": "Historical Figures (Merdeka 1957)",
        "group_slug": "historical_figures_merdeka_1957",
        "description": description,
        "notes": notes,
        "photograph_by": "Arkib Negara Malaysia",
        "location": "Kuala Lumpur, Malaysia",
        "date": "1957",
        "time": "Unknown",
        "other_details": other_details,
        "vector_count": 0,
        "stored_original_image_count": 0,
        "images": [],
        "created_at": Utc::now().to_rfc3339(),
        "updated_at": Utc::now().to_rfc3339(),
    });

    if let Ok(pretty) = serde_json::to_string_pretty(&meta) {
        let _ = fs::write(dir.join("metadata.json"), pretty);
    }
    slug
}

fn location_exists_by_slug_or_name(cfg: &AppConfig, slug: &str, name: &str) -> bool {
    if load_location(cfg, slug).is_some() {
        return true;
    }
    crate::archives::list_locations(cfg).iter().any(|loc| {
        loc.get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.trim().eq_ignore_ascii_case(name.trim()))
    })
}

fn seed_location_if_absent(cfg: &AppConfig, payload: Value) -> String {
    let name = payload["name"].as_str().unwrap_or("");
    let slug = profile_slug(name);
    if location_exists_by_slug_or_name(cfg, &slug, name) {
        return slug;
    }
    if let Some(obj) = payload.as_object() {
        let _ = save_location(cfg, None, obj);
    }
    slug
}

fn document_exists_by_slug_or_title(cfg: &AppConfig, slug: &str, title: &str) -> bool {
    if load_document(cfg, slug).is_some() {
        return true;
    }
    crate::archives::list_documents(cfg).iter().any(|doc| {
        doc.get("title")
            .and_then(Value::as_str)
            .is_some_and(|t| t.trim().eq_ignore_ascii_case(title.trim()))
    })
}

fn seed_document_if_absent(cfg: &AppConfig, payload: Value) -> String {
    let title = payload["title"].as_str().unwrap_or("");
    let slug = profile_slug(title);
    if document_exists_by_slug_or_title(cfg, &slug, title) {
        return slug;
    }
    if let Some(obj) = payload.as_object() {
        let _ = save_document(cfg, None, obj);
    }
    slug
}

/// Idempotently seeds the Merdeka 1957 Malaysian historical cluster as `public_archive` records
/// and cross-entity links. Strictly ADD-ONLY: skips any existing profile, location, document,
/// or link without modifying or deleting existing data.
pub fn seed_merdeka_1957_cluster(cfg: &AppConfig) {
    // 1. People (public_archive)
    let tunku = seed_person_if_absent(
        cfg,
        "Tunku Abdul Rahman Putra Al-Haj",
        "First Prime Minister of the Federation of Malaya (1957–1963) and Malaysia (1963–1970), revered as Bapa Kemerdekaan (Father of Independence).",
        "Led the 1956 Merdeka Mission to London, signed the Independence Agreement (18 February 1956) and Federation of Malaya Agreement (5 August 1957), and proclaimed Malayan independence at Stadium Merdeka on 31 August 1957.",
        &[
            ("Role", "First Prime Minister of Malaya & Malaysia (Bapa Kemerdekaan)"),
            ("Historical Era", "Merdeka 1957 / Federation of Malaya"),
            ("Delegation", "1956 London Merdeka Mission (Alliance Leader)"),
        ],
    );

    let razak = seed_person_if_absent(
        cfg,
        "Tun Abdul Razak Hussein",
        "Second Prime Minister of Malaysia (1970–1976) and Deputy Prime Minister at Independence (1957), revered as Bapa Pembangunan (Father of Development).",
        "Senior member of the 1956 Merdeka Mission to Lancaster House, London, key constitutional negotiator alongside Tunku Abdul Rahman, and Deputy Prime Minister at the Proclamation of Independence on 31 August 1957.",
        &[
            ("Role", "Deputy Prime Minister (1957) & Second Prime Minister of Malaysia"),
            ("Historical Era", "Merdeka 1957 / National Development"),
            ("Delegation", "1956 London Merdeka Mission (UMNO / Alliance)"),
        ],
    );

    let hs_lee = seed_person_if_absent(
        cfg,
        "Tun H.S. Lee",
        "Colonel Tun Sir Henry Hau Shik Lee (1900–1988), Malayan statesman, founding MCA leader, and first Minister of Finance of the independent Federation of Malaya.",
        "Represented the Malayan Chinese Association (MCA) on the 1956 Merdeka Mission to London, signed the Independence Agreement (18 February 1956) and the Federation of Malaya Agreement (5 August 1957).",
        &[
            ("Role", "First Minister of Finance of Malaya & Merdeka Signatory"),
            ("Historical Era", "Merdeka 1957 / Alliance Coalition"),
            ("Delegation", "1956 London Merdeka Mission (MCA Representative)"),
        ],
    );

    // 2. Places (public_archive)
    let stadium_merdeka = seed_location_if_absent(
        cfg,
        json!({
            "name": "Stadium Merdeka, Kuala Lumpur",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Heritage Sites",
            "parent_institution": "National Heritage Site of Malaysia",
            "category": "Historic Monument / Stadium",
            "address": "Jalan Stadium, 50150 Kuala Lumpur, Malaysia",
            "coordinates": "3.1394, 101.7005",
            "historical_significance": "Venue of the official Proclamation of Independence of the Federation of Malaya on 31 August 1957, where Tunku Abdul Rahman Putra Al-Haj led seven chants of 'Merdeka!'.",
            "description": "Purpose-built national stadium in Kuala Lumpur completed in 1957 for the Proclamation of Independence.",
            "notes": "Seeded public archive heritage site (Merdeka 1957 cluster)."
        }),
    );

    let padang_kelab = seed_location_if_absent(
        cfg,
        json!({
            "name": "Padang Kelab Selangor, Kuala Lumpur",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Heritage Sites",
            "parent_institution": "Dataran Merdeka / Royal Selangor Club Field",
            "category": "Historic Square",
            "address": "Jalan Raja, 50050 Kuala Lumpur, Malaysia",
            "coordinates": "3.1486, 101.6937",
            "historical_significance": "Site of the historic midnight ceremony on 30–31 August 1957 where the British Union Jack was lowered for the last time and the Federation of Malaya flag was raised.",
            "description": "Historic colonial parade ground in central Kuala Lumpur, now known as Dataran Merdeka (Independence Square).",
            "notes": "Seeded public archive heritage site (Merdeka 1957 cluster)."
        }),
    );

    let kings_house = seed_location_if_absent(
        cfg,
        json!({
            "name": "King's House, Kuala Lumpur",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Heritage Sites",
            "parent_institution": "Carcosa Seri Negara",
            "category": "Historic Residence / Diplomatic Venue",
            "address": "Taman Tasik Perdana, 50480 Kuala Lumpur, Malaysia",
            "coordinates": "3.1444, 101.6822",
            "historical_significance": "Venue where the Federation of Malaya Agreement 1957 was signed on 5 August 1957 between the Malay Rulers, Alliance leaders, and High Commissioner Sir Donald MacGillivray.",
            "description": "Historic residence at Lake Gardens, Kuala Lumpur, used for the signing of the Federation of Malaya Agreement.",
            "notes": "Seeded public archive heritage site (Merdeka 1957 cluster)."
        }),
    );

    let lancaster_house = seed_location_if_absent(
        cfg,
        json!({
            "name": "Lancaster House, London",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Heritage Sites",
            "parent_institution": "Foreign, Commonwealth & Development Office (UK)",
            "category": "Historic Diplomatic Venue",
            "address": "Stable Yard, St James's, London SW1A 1BB, United Kingdom",
            "coordinates": "51.5040, -0.1393",
            "historical_significance": "Venue of the 1956 Malayan Constitutional Conference where the Merdeka Mission and British Government signed the Independence Agreement on 18 February 1956, fixing 31 August 1957 as Independence Day.",
            "description": "Historic mansion in London where the 1956 Malayan Independence Agreement was negotiated and signed.",
            "notes": "Seeded public archive heritage site (Merdeka 1957 cluster)."
        }),
    );

    // 3. Documents & Events (public_archive)
    let independence_agreement = seed_document_if_absent(
        cfg,
        json!({
            "title": "Independence Agreement (18 February 1956)",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Archival Collection",
            "subject": "London Constitutional Conference & Malayan Independence",
            "category": "Treaty / Constitutional Agreement",
            "year": "1956",
            "script_type": "english",
            "date_created": "18 February 1956",
            "origin_location": "Lancaster House, London",
            "author_or_source": "Merdeka Mission (Alliance & Malay Rulers Representatives) and British Government",
            "summary": "Landmark constitutional agreement signed at Lancaster House, London on 18 February 1956 by the Merdeka Mission led by Tunku Abdul Rahman Putra Al-Haj, Tun Abdul Razak Hussein, and Tun H.S. Lee, securing self-government and setting 31 August 1957 as the date for Malayan independence.",
            "notes": "Seeded public archive historical record (Merdeka 1957 cluster).",
            "key_topics": ["Merdeka 1957", "London Constitutional Conference", "Self-Government", "Independence"],
            "key_names": ["Tunku Abdul Rahman Putra Al-Haj", "Tun Abdul Razak Hussein", "Tun H.S. Lee"],
            "key_dates": ["18 February 1956", "31 August 1957"]
        }),
    );

    let federation_agreement = seed_document_if_absent(
        cfg,
        json!({
            "title": "Federation of Malaya Agreement (5 August 1957)",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Archival Collection",
            "subject": "Constitutional Establishment of the Independent Federation of Malaya",
            "category": "Treaty / Constitutional Agreement",
            "year": "1957",
            "script_type": "mixed",
            "date_created": "5 August 1957",
            "origin_location": "King's House, Kuala Lumpur",
            "author_or_source": "Malay Rulers, Federation of Malaya Alliance Leaders, and British High Commissioner",
            "summary": "Formal constitutional agreement signed at King's House, Kuala Lumpur on 5 August 1957 establishing the independent Federation of Malaya effective 31 August 1957, signed by the Malay Rulers and national leaders including Tunku Abdul Rahman Putra Al-Haj and Tun H.S. Lee.",
            "notes": "Preserved by Arkib Negara Malaysia. Seeded public archive record.",
            "key_topics": ["Federation of Malaya", "Federal Constitution", "Merdeka 1957"],
            "key_names": ["Tunku Abdul Rahman Putra Al-Haj", "Tun Abdul Razak Hussein", "Tun H.S. Lee"],
            "key_dates": ["5 August 1957", "31 August 1957"]
        }),
    );

    let proclamation = seed_document_if_absent(
        cfg,
        json!({
            "title": "Proclamation of Independence (31 August 1957)",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Archival Collection",
            "subject": "Pemasyhuran Kemerdekaan Persekutuan Tanah Melayu",
            "category": "Proclamation / National Founding Document",
            "year": "1957",
            "script_type": "mixed",
            "date_created": "31 August 1957",
            "origin_location": "Stadium Merdeka, Kuala Lumpur",
            "author_or_source": "Tunku Abdul Rahman Putra Al-Haj, Prime Minister of the Federation of Malaya",
            "summary": "Founding declaration (Pemasyhuran Kemerdekaan) issued in Jawi and English and read aloud by Tunku Abdul Rahman Putra Al-Haj at Stadium Merdeka, Kuala Lumpur on 31 August 1957 following the midnight flag-raising at Padang Kelab Selangor.",
            "notes": "Original Jawi and English instruments preserved by Arkib Negara Malaysia.",
            "key_topics": ["Pemasyhuran Kemerdekaan", "Merdeka 1957", "Jawi Manuscript", "Sovereignty"],
            "key_names": ["Tunku Abdul Rahman Putra Al-Haj", "Tun Abdul Razak Hussein"],
            "key_dates": ["31 August 1957"]
        }),
    );

    let arkib_formation = seed_document_if_absent(
        cfg,
        json!({
            "title": "Formation of Arkib Negara Malaysia (1 December 1957)",
            "guest_visibility": "public_archive",
            "group": "Merdeka 1957 Archival Collection",
            "subject": "Establishment of the Public Records Office / National Archives of Malaysia",
            "category": "Institutional Milestone / Historical Event",
            "year": "1957",
            "script_type": "mixed",
            "date_created": "1 December 1957",
            "origin_location": "Kuala Lumpur, Malaysia",
            "author_or_source": "Government of the Federation of Malaya",
            "summary": "Established on 1 December 1957 as the Public Records Office (Pejabat Rekod Awam) three months after independence, later renamed Arkib Negara Malaysia (National Archives of Malaysia) to preserve the nation's constitutional treaties, proclamations, and documentary heritage.",
            "notes": "Seeded public archive institutional milestone (Merdeka 1957 cluster).",
            "key_topics": ["Arkib Negara Malaysia", "Public Records Office", "Archival Heritage", "1957"],
            "key_names": ["Arkib Negara Malaysia"],
            "key_dates": ["1 December 1957"]
        }),
    );

    // 4. Cross-entity links (all public_archive, idempotent INSERT OR IGNORE)
    let links: Vec<(&str, &str, &str, &str, &str, &str, &str)> = vec![
        // Person <-> Person (colleague_of / delegation peers)
        (
            "person",
            &tunku,
            "colleague_of",
            "person",
            &razak,
            "Tun Abdul Razak Hussein",
            "1956 London Merdeka Mission delegation colleagues",
        ),
        (
            "person",
            &tunku,
            "colleague_of",
            "person",
            &hs_lee,
            "Tun H.S. Lee",
            "1956 London Merdeka Mission & Independence Cabinet colleagues",
        ),
        (
            "person",
            &razak,
            "colleague_of",
            "person",
            &hs_lee,
            "Tun H.S. Lee",
            "1956 London Constitutional Conference & Alliance Cabinet colleague",
        ),
        // Person <-> Place (proclaimed_independence_at, signed_agreement_at, associated_with)
        (
            "person",
            &tunku,
            "proclaimed_independence_at",
            "place",
            &stadium_merdeka,
            "Stadium Merdeka, Kuala Lumpur",
            "Proclaimed independence with seven chants of 'Merdeka!' on 31 August 1957",
        ),
        (
            "person",
            &tunku,
            "associated_with",
            "place",
            &padang_kelab,
            "Padang Kelab Selangor, Kuala Lumpur",
            "Attended midnight Union Jack lowering & Malayan flag raising (30–31 August 1957)",
        ),
        (
            "person",
            &tunku,
            "signed_agreement_at",
            "place",
            &lancaster_house,
            "Lancaster House, London",
            "Led Merdeka Mission and signed the Independence Agreement on 18 February 1956",
        ),
        (
            "person",
            &tunku,
            "signed_agreement_at",
            "place",
            &kings_house,
            "King's House, Kuala Lumpur",
            "Signed the Federation of Malaya Agreement on 5 August 1957",
        ),
        (
            "person",
            &razak,
            "signed_agreement_at",
            "place",
            &lancaster_house,
            "Lancaster House, London",
            "Merdeka Mission delegate at the 1956 London Constitutional Conference",
        ),
        (
            "person",
            &razak,
            "signed_agreement_at",
            "place",
            &kings_house,
            "King's House, Kuala Lumpur",
            "Attended and supported the Federation of Malaya Agreement signing (5 August 1957)",
        ),
        (
            "person",
            &razak,
            "associated_with",
            "place",
            &stadium_merdeka,
            "Stadium Merdeka, Kuala Lumpur",
            "Attended the Proclamation of Independence as Deputy Prime Minister (31 August 1957)",
        ),
        (
            "person",
            &hs_lee,
            "signed_agreement_at",
            "place",
            &lancaster_house,
            "Lancaster House, London",
            "MCA representative on the Merdeka Mission signing the 1956 Independence Agreement",
        ),
        (
            "person",
            &hs_lee,
            "signed_agreement_at",
            "place",
            &kings_house,
            "King's House, Kuala Lumpur",
            "Signatory to the Federation of Malaya Agreement on 5 August 1957",
        ),
        // Person <-> Document (signed, delivered, associated_with)
        (
            "person",
            &tunku,
            "signed",
            "document",
            &independence_agreement,
            "Independence Agreement (18 February 1956)",
            "Chief signatory for the Alliance Merdeka Mission in London",
        ),
        (
            "person",
            &tunku,
            "signed",
            "document",
            &federation_agreement,
            "Federation of Malaya Agreement (5 August 1957)",
            "Signed on behalf of the Federation of Malaya at King's House",
        ),
        (
            "person",
            &tunku,
            "delivered",
            "document",
            &proclamation,
            "Proclamation of Independence (31 August 1957)",
            "Read the Pemasyhuran Kemerdekaan aloud at Stadium Merdeka",
        ),
        (
            "person",
            &razak,
            "signed",
            "document",
            &independence_agreement,
            "Independence Agreement (18 February 1956)",
            "Co-delegate and signatory of the 1956 London Merdeka Mission",
        ),
        (
            "person",
            &razak,
            "associated_with",
            "document",
            &federation_agreement,
            "Federation of Malaya Agreement (5 August 1957)",
            "Key constitutional architect and Deputy Prime Minister",
        ),
        (
            "person",
            &hs_lee,
            "signed",
            "document",
            &independence_agreement,
            "Independence Agreement (18 February 1956)",
            "MCA delegate and signatory of the London Independence Agreement",
        ),
        (
            "person",
            &hs_lee,
            "signed",
            "document",
            &federation_agreement,
            "Federation of Malaya Agreement (5 August 1957)",
            "Signatory and first Finance Minister of the Federation of Malaya",
        ),
        // Document <-> Place / Event / Date (signed_at, held_at, date, references)
        (
            "document",
            &independence_agreement,
            "signed_at",
            "place",
            &lancaster_house,
            "Lancaster House, London",
            "Signed at Lancaster House, London on 18 February 1956",
        ),
        (
            "document",
            &independence_agreement,
            "date",
            "metadata",
            "18_February_1956",
            "18 February 1956",
            "Date of signing of the London Independence Agreement",
        ),
        (
            "document",
            &federation_agreement,
            "signed_at",
            "place",
            &kings_house,
            "King's House, Kuala Lumpur",
            "Signed at King's House, Kuala Lumpur on 5 August 1957",
        ),
        (
            "document",
            &federation_agreement,
            "date",
            "metadata",
            "5_August_1957",
            "5 August 1957",
            "Date of signing of the Federation of Malaya Agreement",
        ),
        (
            "document",
            &proclamation,
            "held_at",
            "place",
            &stadium_merdeka,
            "Stadium Merdeka, Kuala Lumpur",
            "Proclaimed at Stadium Merdeka, Kuala Lumpur on 31 August 1957",
        ),
        (
            "document",
            &proclamation,
            "associated_with",
            "place",
            &padang_kelab,
            "Padang Kelab Selangor, Kuala Lumpur",
            "Preceded by the midnight Union Jack lowering & Malayan flag raising",
        ),
        (
            "document",
            &proclamation,
            "date",
            "metadata",
            "31_August_1957",
            "31 August 1957",
            "Hari Merdeka — Independence Day of the Federation of Malaya",
        ),
        (
            "document",
            &arkib_formation,
            "date",
            "metadata",
            "1_December_1957",
            "1 December 1957",
            "Founding date of the Public Records Office (Arkib Negara Malaysia)",
        ),
        (
            "document",
            &arkib_formation,
            "references",
            "document",
            &proclamation,
            "Proclamation of Independence (31 August 1957)",
            "National custodian preserving the Jawi & English Proclamation instruments",
        ),
        (
            "document",
            &arkib_formation,
            "references",
            "document",
            &federation_agreement,
            "Federation of Malaya Agreement (5 August 1957)",
            "Preserves the 1957 constitutional independence agreements",
        ),
    ];

    for (st, sid, rel, tt, tid, label, note) in links {
        let entry = EntityRelation {
            id: make_relation_id(st, sid, rel, tt, tid),
            source_type: st.to_string(),
            source_id: sid.to_string(),
            relation: rel.to_string(),
            target_type: tt.to_string(),
            target_id: tid.to_string(),
            label: label.to_string(),
            visibility: "public_archive".to_string(),
            note: note.to_string(),
        };
        let _ = upsert_relation_if_absent(cfg, &entry);
    }

    // Migrate previously seeded asymmetric colleague_of notes to direction-neutral text.
    if let Ok(conn) = open_relations_db(cfg) {
        let note_migrations = [
            (
                make_relation_id("person", &tunku, "colleague_of", "person", &razak),
                "Merdeka Mission delegation peer and Deputy Prime Minister (1957)",
                "1956 London Merdeka Mission delegation colleagues",
            ),
            (
                make_relation_id("person", &tunku, "colleague_of", "person", &hs_lee),
                "Merdeka Mission delegation peer and First Minister of Finance (1957)",
                "1956 London Merdeka Mission & Independence Cabinet colleagues",
            ),
        ];
        for (rel_id, old_note, new_note) in note_migrations {
            let _ = conn.execute(
                "UPDATE entity_relations SET note = ?1 WHERE id = ?2 AND note = ?3",
                params![new_note, rel_id, old_note],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::try_handle_archival_relation_or_entity_query;
    use uuid::Uuid;

    fn make_isolated_test_config(tag: &str) -> (PathBuf, AppConfig) {
        let root = std::env::temp_dir().join(format!("arkib_rel_test_{tag}_{}", Uuid::new_v4().simple()));
        let mut cfg = AppConfig::load();
        cfg.project_root = root.clone();
        cfg.profile_dir = root.join("processed").join("profiles");
        cfg.locations_dir = root.join("processed").join("locations");
        cfg.documents_dir = root.join("processed").join("documents");
        cfg.location_web_dir = root.join("web").join("locations");
        cfg.document_web_dir = root.join("web").join("documents");
        cfg.profile_web_dir = root.join("web").join("profiles");
        cfg.location_groups_file = root.join("processed").join("location_groups.json");
        cfg.document_groups_file = root.join("processed").join("document_groups.json");
        cfg.people_groups_file = root.join("processed").join("people_groups.json");
        fs::create_dir_all(&cfg.profile_dir).unwrap();
        fs::create_dir_all(&cfg.locations_dir).unwrap();
        fs::create_dir_all(&cfg.documents_dir).unwrap();
        fs::create_dir_all(&cfg.location_web_dir).unwrap();
        fs::create_dir_all(&cfg.document_web_dir).unwrap();
        (root, cfg)
    }

    #[test]
    fn test_merdeka_seed_is_additive_and_preserves_existing_profiles() {
        let (root, cfg) = make_isolated_test_config("additive");

        // Pre-populate an existing enrolled person (must NEVER be deleted or overwritten)
        let existing_dir = cfg.profile_dir.join("Existing_VIP");
        fs::create_dir_all(existing_dir.join("images")).unwrap();
        let sentinel = json!({
            "identity": "Existing VIP",
            "guest_visibility": "restricted",
            "notes": "Pre-existing confidential record — must stay untouched",
            "vector_count": 3
        });
        fs::write(
            existing_dir.join("metadata.json"),
            serde_json::to_string_pretty(&sentinel).unwrap(),
        )
        .unwrap();

        // Seed twice to verify strict idempotency
        seed_merdeka_1957_cluster(&cfg);
        seed_merdeka_1957_cluster(&cfg);

        // (a) Existing profile is completely untouched
        let raw = fs::read_to_string(existing_dir.join("metadata.json")).unwrap();
        let loaded: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(loaded["identity"], "Existing VIP");
        assert_eq!(loaded["guest_visibility"], "restricted");
        assert_eq!(
            loaded["notes"],
            "Pre-existing confidential record — must stay untouched"
        );
        assert_eq!(loaded["vector_count"], 3);

        // Seeded Merdeka 1957 people exist as public_archive
        let tunku_slug = profile_slug("Tunku Abdul Rahman Putra Al-Haj");
        let tunku_raw = fs::read_to_string(cfg.profile_dir.join(&tunku_slug).join("metadata.json")).unwrap();
        let tunku_meta: Value = serde_json::from_str(&tunku_raw).unwrap();
        assert_eq!(tunku_meta["guest_visibility"], "public_archive");

        // Idempotency check: no duplicate links created on second seed call
        let links = get_related_entities(&cfg, "person", &tunku_slug, true);
        let unique_ids: HashSet<_> = links.iter().map(|l| l.id.clone()).collect();
        assert_eq!(links.len(), unique_ids.len());
        assert!(links.len() >= 8, "Expected rich cross-entity links for Tunku, got {}", links.len());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_bidirectional_cross_entity_links_and_natural_queries() {
        let (root, cfg) = make_isolated_test_config("links");
        seed_merdeka_1957_cluster(&cfg);

        let tunku = profile_slug("Tunku Abdul Rahman Putra Al-Haj");
        let razak = profile_slug("Tun Abdul Razak Hussein");
        let stadium = profile_slug("Stadium Merdeka, Kuala Lumpur");
        let indep_doc = profile_slug("Independence Agreement (18 February 1956)");
        let lancaster = profile_slug("Lancaster House, London");

        // (b1) person <-> person (bidirectional)
        let tunku_links = get_related_entities(&cfg, "person", &tunku, false);
        assert!(
            tunku_links.iter().any(|l| l.peer_type == "person" && l.peer_id == razak && l.relation == "colleague_of"),
            "Expected Tunku -> Tun Abdul Razak colleague_of link"
        );
        let razak_links = get_related_entities(&cfg, "person", &razak, false);
        assert!(
            razak_links.iter().any(|l| l.peer_type == "person" && l.peer_id == tunku && l.relation == "colleague_of"),
            "Expected bidirectional Tun Abdul Razak <- Tunku colleague_of link"
        );

        // (b2) person <-> place (bidirectional)
        assert!(
            tunku_links.iter().any(|l| l.peer_type == "place" && l.peer_id == stadium && l.relation == "proclaimed_independence_at"),
            "Expected Tunku -> Stadium Merdeka link"
        );
        let stadium_links = get_related_entities(&cfg, "place", &stadium, false);
        assert!(
            stadium_links.iter().any(|l| l.peer_type == "person" && l.peer_id == tunku),
            "Expected bidirectional Stadium Merdeka <- Tunku link"
        );

        // (b3) person <-> document (bidirectional)
        assert!(
            tunku_links.iter().any(|l| l.peer_type == "document" && l.peer_id == indep_doc && l.relation == "signed"),
            "Expected Tunku -> Independence Agreement signed link"
        );
        let doc_links = get_related_entities(&cfg, "document", &indep_doc, false);
        assert!(
            doc_links.iter().any(|l| l.peer_type == "person" && l.peer_id == tunku),
            "Expected bidirectional Independence Agreement <- Tunku link"
        );

        // (b4) document <-> place (bidirectional)
        assert!(
            doc_links.iter().any(|l| l.peer_type == "place" && l.peer_id == lancaster && l.relation == "signed_at"),
            "Expected Independence Agreement -> Lancaster House signed_at link"
        );
        let lancaster_links = get_related_entities(&cfg, "place", &lancaster, false);
        assert!(
            lancaster_links.iter().any(|l| l.peer_type == "document" && l.peer_id == indep_doc),
            "Expected bidirectional Lancaster House <- Independence Agreement link"
        );

        // Grouped Related Records formatting (EN & BM)
        let en_sec = format_related_records_section(&cfg, "person", &tunku, false, true);
        assert!(en_sec.contains("**Related Records**"));
        assert!(en_sec.contains("**People:**"));
        assert!(en_sec.contains("**Places:**"));
        assert!(en_sec.contains("**Documents & Events:**"));

        let bm_sec = format_related_records_section(&cfg, "person", &tunku, false, false);
        assert!(bm_sec.contains("**Rekod Berkaitan**"));
        assert!(bm_sec.contains("**Tokoh / Individu:**"));
        assert!(bm_sec.contains("**Lokasi:**"));
        assert!(bm_sec.contains("**Dokumen & Peristiwa:**"));

        // Natural relationship queries
        let q1 = try_handle_archival_relation_or_entity_query(
            &cfg,
            "How is Tunku Abdul Rahman related to Stadium Merdeka?",
            false,
            true,
        )
        .expect("q1 must match");
        assert!(q1.contains("Tunku Abdul Rahman Putra Al-Haj"));
        assert!(q1.contains("Stadium Merdeka, Kuala Lumpur"));
        assert!(q1.contains("proclaimed independence at"));

        let q2 = try_handle_archival_relation_or_entity_query(
            &cfg,
            "What documents are connected to Tunku Abdul Rahman?",
            false,
            true,
        )
        .expect("q2 must match");
        assert!(q2.contains("Independence Agreement (18 February 1956)"));
        assert!(q2.contains("Federation of Malaya Agreement (5 August 1957)"));
        assert!(q2.contains("Proclamation of Independence (31 August 1957)"));

        let q3 = try_handle_archival_relation_or_entity_query(
            &cfg,
            "Who else is linked to the Independence Agreement?",
            false,
            true,
        )
        .expect("q3 must match");
        assert!(q3.contains("Tunku Abdul Rahman Putra Al-Haj"));
        assert!(q3.contains("Tun Abdul Razak Hussein"));
        assert!(q3.contains("Tun H.S. Lee"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_guest_never_sees_restricted_linked_entities() {
        let (root, cfg) = make_isolated_test_config("guest_privacy");
        seed_merdeka_1957_cluster(&cfg);

        // Create a restricted person and a restricted document
        let restricted_person_dir = cfg.profile_dir.join("Secret_Informant");
        fs::create_dir_all(restricted_person_dir.join("images")).unwrap();
        fs::write(
            restricted_person_dir.join("metadata.json"),
            serde_json::to_string_pretty(&json!({
                "identity": "Secret Informant",
                "guest_visibility": "restricted",
                "notes": "Classified staff-only profile"
            }))
            .unwrap(),
        )
        .unwrap();

        let _ = save_document(
            &cfg,
            None,
            json!({
                "title": "Classified Cabinet Memo 1957",
                "guest_visibility": "restricted",
                "summary": "Internal restricted briefing"
            })
            .as_object()
            .unwrap(),
        );

        let tunku = profile_slug("Tunku Abdul Rahman Putra Al-Haj");
        let restricted_doc = profile_slug("Classified Cabinet Memo 1957");

        // Even if a link is mistakenly marked "public_archive", its restricted target MUST fail-closed for Guest!
        let _ = upsert_relation_if_absent(
            &cfg,
            &EntityRelation {
                id: String::new(),
                source_type: "person".into(),
                source_id: tunku.clone(),
                relation: "associated_with".into(),
                target_type: "person".into(),
                target_id: "Secret_Informant".into(),
                label: "Secret Informant".into(),
                visibility: "public_archive".into(),
                note: "Must never appear in Guest mode".into(),
            },
        );
        let _ = upsert_relation_if_absent(
            &cfg,
            &EntityRelation {
                id: String::new(),
                source_type: "person".into(),
                source_id: tunku.clone(),
                relation: "references".into(),
                target_type: "document".into(),
                target_id: restricted_doc.clone(),
                label: "Classified Cabinet Memo 1957".into(),
                visibility: "restricted".into(),
                note: "Staff-only memo".into(),
            },
        );

        // Guest query: MUST exclude both restricted targets
        let guest_links = get_related_entities(&cfg, "person", &tunku, false);
        assert!(
            !guest_links.iter().any(|l| l.peer_id == "Secret_Informant" || l.peer_id == restricted_doc),
            "Guest MUST NEVER see restricted linked entities"
        );
        let guest_md = format_related_records_section(&cfg, "person", &tunku, false, true);
        assert!(!guest_md.contains("Secret Informant"));
        assert!(!guest_md.contains("Classified Cabinet Memo 1957"));

        // Guest pairwise query mentioning a restricted person must fail closed with zero leakage
        let guest_pair = try_handle_archival_relation_or_entity_query(
            &cfg,
            "How is Secret Informant related to Tunku Abdul Rahman?",
            false,
            true,
        )
        .expect("Pairwise guest query returns neutral fail-closed reply");
        assert!(!guest_pair.contains("Secret Informant"));

        // Staff query: authorized to see both restricted links
        let staff_links = get_related_entities(&cfg, "person", &tunku, true);
        assert!(staff_links.iter().any(|l| l.peer_id == "Secret_Informant"));
        assert!(staff_links.iter().any(|l| l.peer_id == restricted_doc));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_colleague_notes_are_direction_neutral_and_migrated() {
        let (root, cfg) = make_isolated_test_config("colleague_notes");
        seed_merdeka_1957_cluster(&cfg);

        let tunku = profile_slug("Tunku Abdul Rahman Putra Al-Haj");
        let razak = profile_slug("Tun Abdul Razak Hussein");
        let hs_lee = profile_slug("Tun H.S. Lee");

        // Simulate old asymmetric notes already stored in SQLite
        let tunku_razak_id = make_relation_id("person", &tunku, "colleague_of", "person", &razak);
        let tunku_hs_lee_id = make_relation_id("person", &tunku, "colleague_of", "person", &hs_lee);
        let conn = open_relations_db(&cfg).unwrap();
        conn.execute(
            "UPDATE entity_relations SET note = ?1 WHERE id = ?2",
            params![
                "Merdeka Mission delegation peer and Deputy Prime Minister (1957)",
                tunku_razak_id
            ],
        )
        .unwrap();
        conn.execute(
            "UPDATE entity_relations SET note = ?1 WHERE id = ?2",
            params![
                "Merdeka Mission delegation peer and First Minister of Finance (1957)",
                tunku_hs_lee_id
            ],
        )
        .unwrap();
        drop(conn);

        // Re-running startup seed migrates them in place
        seed_merdeka_1957_cluster(&cfg);

        let hs_lee_links = get_related_entities(&cfg, "person", &hs_lee, false);
        let tunku_from_hs_lee = hs_lee_links
            .iter()
            .find(|l| l.peer_id == tunku && l.relation == "colleague_of")
            .expect("Expected Tunku colleague_of link from Tun H.S. Lee");
        assert_eq!(
            tunku_from_hs_lee.note,
            "1956 London Merdeka Mission & Independence Cabinet colleagues"
        );
        assert!(!tunku_from_hs_lee.note.contains("First Minister of Finance"));

        let razak_links = get_related_entities(&cfg, "person", &razak, false);
        let tunku_from_razak = razak_links
            .iter()
            .find(|l| l.peer_id == tunku && l.relation == "colleague_of")
            .expect("Expected Tunku colleague_of link from Tun Abdul Razak");
        assert_eq!(
            tunku_from_razak.note,
            "1956 London Merdeka Mission delegation colleagues"
        );
        assert!(!tunku_from_razak.note.contains("Deputy Prime Minister"));

        let _ = fs::remove_dir_all(&root);
    }
}
