//! Tool & Memory RAG with Embeddings (`nomic-embed-text`) + Hybrid BM25/Cosine RRF Reranker
//!
//! Solves the "All-in-One" scaling bottleneck on 16 GB RAM CPU:
//! - Instead of stuffing 25–100 MCP tool schemas into an LLM every turn, embeds the query in ~20ms
//!   via local `nomic-embed-text:latest` (274 MB) + lexical BM25 scoring, then reranks via
//!   Reciprocal Rank Fusion (RRF) to pick only the top-K relevant specialist agents, saved skills,
//!   episodic memories, and reflection lessons.
//! - Gracefully degrades to pure BM25 lexical reranking if Ollama is offline.

use crate::memory::{EpisodeRecord, ReflectionNote, SkillStep, list_skills, load_all_reflections, load_recent_episodes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

static EMBED_CACHE: OnceLock<Mutex<HashMap<String, Vec<f32>>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCard {
    pub id: String,
    pub kind: String, // "specialist" | "skill"
    pub agent: String,
    pub default_action: String,
    pub description: String,
    pub requires_image: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RerankHit {
    pub id: String,
    pub kind: String,
    pub agent: String,
    pub default_action: String,
    pub score: f64,
    pub lexical_score: f64,
    pub semantic_score: f64,
}

pub fn builtin_agent_cards() -> Vec<AgentCard> {
    vec![
        AgentCard {
            id: "specialist:jawi_htr".into(),
            kind: "specialist".into(),
            agent: "jawi_htr".into(),
            default_action: "decode_jawi".into(),
            description: "Read, transcribe, decode handwritten or printed Jawi script, classical Malay manuscript, hikayat, surat lama, tulisan Jawi to Rumi DBP, Kraken HTR, unvocalized Jawi letters چ ڠ ڤ ݢ ۏ ڽ.".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:document_ocr".into(),
            kind: "specialist".into(),
            agent: "document_ocr".into(),
            default_action: "ocr_document".into(),
            description: "Extract printed text from PDF, scanned letter, form, receipt, table, English or Rumi document OCR using PyMuPDF ImageMagick PaddleOCR.".into(),
            requires_image: true,
        },
        AgentCard {
            id: "specialist:dbp_translator".into(),
            kind: "specialist".into(),
            agent: "dbp_translator".into(),
            default_action: "translate_ms".into(),
            description: "Translate English to Standard Bahasa Melayu Malaysia DBP ms-MY, terjemah bahasa Melayu rasmi, fix Indonesian language leakage (kantor, bisa, karena, formulir, kualitas).".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:image_restoration".into(),
            kind: "specialist".into(),
            agent: "image_restoration".into(),
            default_action: "auto".into(),
            description: "Enhance, clean, sharpen, upscale 2x 4x blurry photo, yellowed faded manuscript cleaning, signboard ROI crop, restore blurry human face portrait CodeFormer, assess image quality damage conservation.".into(),
            requires_image: true,
        },
        AgentCard {
            id: "specialist:face_biometrics".into(),
            kind: "specialist".into(),
            agent: "face_biometrics".into(),
            default_action: "identify_faces".into(),
            description: "Identify person face in photo, siapa individu dalam gambar, biometric face recognition YuNet MobileFaceNet, search archival identity directory and reference photos.".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:media_forensics".into(),
            kind: "specialist".into(),
            agent: "media_forensics".into(),
            default_action: "detect_authenticity".into(),
            description: "Check if image is fake, edited, tampered, spliced, AI generated, deepfake, authenticity forensics C2PA EXIF DQT ELA copy-move, verify SHA-256 archive integrity checksum.".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:archive_catalog".into(),
            kind: "specialist".into(),
            agent: "archive_catalog".into(),
            default_action: "search_documents".into(),
            description: "Search archived documents cross-script Rumi and Jawi, cari rekod dokumen lokasi arkib, list identities, check system health status.".into(),
            requires_image: false,
        },
    ]
}

pub fn build_full_tool_cards(data_dir: &Path) -> Vec<AgentCard> {
    let mut cards = builtin_agent_cards();
    for sk in list_skills(data_dir) {
        let step_desc = sk
            .steps
            .iter()
            .map(|s| format!("{} {}", s.agent, s.action))
            .collect::<Vec<_>>()
            .join(" ");
        cards.push(AgentCard {
            id: format!("skill:{}", sk.slug),
            kind: "skill".into(),
            agent: sk.slug.clone(),
            default_action: "run_skill".into(),
            description: format!("Saved skill {} {}: {} {}", sk.name, sk.slug, sk.description, step_desc),
            requires_image: false,
        });
    }
    cards
}

fn tokenize(s: &str) -> Vec<String> {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric() && !('\u{0600}'..='\u{077F}').contains(&c))
        .filter(|w| w.len() >= 2)
        .map(|w| w.to_string())
        .collect()
}

pub fn lexical_overlap_score(query: &str, doc: &str) -> f64 {
    let q_tokens: HashSet<String> = tokenize(query).into_iter().collect();
    if q_tokens.is_empty() {
        return 0.0;
    }
    let d_tokens: Vec<String> = tokenize(doc);
    let d_set: HashSet<&String> = d_tokens.iter().collect();
    let mut matched = 0.0;
    for qt in &q_tokens {
        if d_set.contains(qt) {
            matched += 1.0;
        } else if d_tokens.iter().any(|dt| dt.starts_with(qt.as_str()) || qt.starts_with(dt.as_str())) {
            matched += 0.6;
        }
    }
    (matched / (q_tokens.len() as f64)).min(1.0)
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let xf = *x as f64;
        let yf = *y as f64;
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    if na <= 0.0 || nb <= 0.0 {
        0.0
    } else {
        (dot / (na.sqrt() * nb.sqrt())).clamp(-1.0, 1.0)
    }
}

/// Fetch dense 768-dim embedding from local `nomic-embed-text:latest` (274 MB) with in-memory cache.
pub async fn embed_text_cached(text: &str) -> Option<Vec<f32>> {
    let key = text.trim().to_string();
    if key.is_empty() {
        return None;
    }
    let cache = EMBED_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(vec) = guard.get(&key)
    {
        return Some(vec.clone());
    }

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .ok()?;
    let resp = client
        .post("http://127.0.0.1:11434/api/embeddings")
        .json(&json!({
            "model": "nomic-embed-text:latest",
            "prompt": key
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let arr = body.get("embedding").and_then(Value::as_array)?;
    let vec: Vec<f32> = arr
        .iter()
        .filter_map(|v| v.as_f64().map(|f| f as f32))
        .collect();
    if vec.is_empty() {
        return None;
    }
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(key, vec.clone());
    }
    Some(vec)
}

/// Hybrid BM25/Lexical + Dense Embedding Reciprocal Rank Fusion (RRF) Reranker.
pub fn hybrid_rerank_cards(
    query: &str,
    cards: &[AgentCard],
    query_emb: Option<&[f32]>,
    card_embs: &[Option<Vec<f32>>],
    has_image: bool,
    top_k: usize,
) -> Vec<RerankHit> {
    let mut lex_scores: Vec<(usize, f64)> = cards
        .iter()
        .enumerate()
        .map(|(i, c)| (i, lexical_overlap_score(query, &c.description)))
        .collect();
    lex_scores.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut sem_scores: Vec<(usize, f64)> = cards
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let s = match (query_emb, card_embs.get(i).and_then(|o| o.as_deref())) {
                (Some(qe), Some(ce)) => cosine_similarity(qe, ce).max(0.0),
                _ => 0.0,
            };
            (i, s)
        })
        .collect();
    sem_scores.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut lex_rank = vec![cards.len(); cards.len()];
    let mut lex_val = vec![0.0; cards.len()];
    for (rank, (idx, sc)) in lex_scores.iter().enumerate() {
        lex_rank[*idx] = rank + 1;
        lex_val[*idx] = *sc;
    }

    let mut sem_rank = vec![cards.len(); cards.len()];
    let mut sem_val = vec![0.0; cards.len()];
    for (rank, (idx, sc)) in sem_scores.iter().enumerate() {
        sem_rank[*idx] = rank + 1;
        sem_val[*idx] = *sc;
    }

    let has_dense = query_emb.is_some();
    let k = 10.0;
    let mut hits: Vec<RerankHit> = cards
        .iter()
        .enumerate()
        .filter(|(_, c)| has_image || !c.requires_image)
        .map(|(i, c)| {
            let rrf = if has_dense {
                (1.0 / (k + lex_rank[i] as f64)) + (1.0 / (k + sem_rank[i] as f64))
            } else {
                1.0 / (k + lex_rank[i] as f64)
            };
            // Normalized combined score in [0, 1]
            let raw_blend = if has_dense {
                0.45 * lex_val[i] + 0.55 * sem_val[i]
            } else {
                lex_val[i]
            };
            let score = (0.70 * raw_blend + 0.30 * (rrf * k)).min(1.0);
            RerankHit {
                id: c.id.clone(),
                kind: c.kind.clone(),
                agent: c.agent.clone(),
                default_action: c.default_action.clone(),
                score,
                lexical_score: lex_val[i],
                semantic_score: sem_val[i],
            }
        })
        .collect();

    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.truncate(top_k);
    hits
}

/// Async Tool RAG entry point: embeds query + cached agent/skill cards and returns top-K reranked hits.
pub async fn retrieve_top_tools(
    data_dir: &Path,
    query: &str,
    has_image: bool,
    top_k: usize,
) -> Vec<RerankHit> {
    let cards = build_full_tool_cards(data_dir);
    let q_emb = embed_text_cached(query).await;
    let mut c_embs: Vec<Option<Vec<f32>>> = Vec::with_capacity(cards.len());
    if q_emb.is_some() {
        for c in &cards {
            c_embs.push(embed_text_cached(&c.description).await);
        }
    } else {
        c_embs.resize(cards.len(), None);
    }
    hybrid_rerank_cards(query, &cards, q_emb.as_deref(), &c_embs, has_image, top_k)
}

/// Semantic + lexical reranked episodic memory recall (top-K relevant past tasks).
pub async fn retrieve_relevant_episodes(
    data_dir: &Path,
    query: &str,
    top_k: usize,
) -> Vec<EpisodeRecord> {
    let eps = load_recent_episodes(data_dir, 60);
    if eps.is_empty() {
        return Vec::new();
    }
    let q_emb = embed_text_cached(query).await;
    let mut scored: Vec<(f64, EpisodeRecord)> = Vec::with_capacity(eps.len());
    for ep in eps {
        let doc = format!("{} {} {}", ep.user_intent, ep.summary, ep.agents_used.join(" "));
        let lex = lexical_overlap_score(query, &doc);
        let sem = if let Some(ref qe) = q_emb
            && let Some(de) = embed_text_cached(&doc).await
        {
            cosine_similarity(qe, &de).max(0.0)
        } else {
            0.0
        };
        let sc = if q_emb.is_some() {
            0.40 * lex + 0.60 * sem
        } else {
            lex
        };
        scored.push((sc, ep));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored
        .into_iter()
        .filter(|(sc, _)| *sc > 0.15)
        .take(top_k)
        .map(|(_, ep)| ep)
        .collect()
}

/// Semantic + lexical reranked reflection recall (top-K approved lessons).
pub async fn retrieve_relevant_reflections(
    data_dir: &Path,
    query: &str,
    top_k: usize,
) -> Vec<ReflectionNote> {
    let notes: Vec<ReflectionNote> = load_all_reflections(data_dir)
        .into_iter()
        .filter(|r| r.status == "APPROVED")
        .collect();
    if notes.is_empty() {
        return Vec::new();
    }
    let q_emb = embed_text_cached(query).await;
    let mut scored: Vec<(f64, ReflectionNote)> = Vec::with_capacity(notes.len());
    for n in notes {
        let doc = format!("{} {} {}", n.agent, n.what_went_wrong, n.fix_rule);
        let lex = lexical_overlap_score(query, &doc);
        let sem = if let Some(ref qe) = q_emb
            && let Some(de) = embed_text_cached(&doc).await
        {
            cosine_similarity(qe, &de).max(0.0)
        } else {
            0.0
        };
        let sc = if q_emb.is_some() {
            0.40 * lex + 0.60 * sem
        } else {
            lex
        };
        scored.push((sc, n));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored
        .into_iter()
        .filter(|(sc, _)| *sc > 0.15)
        .take(top_k)
        .map(|(_, n)| n)
        .collect()
}

pub fn hit_to_skill_step(hit: &RerankHit) -> SkillStep {
    SkillStep {
        agent: hit.agent.clone(),
        action: hit.default_action.clone(),
        params: json!({ "rag_score": hit.score }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hybrid_rerank_selects_right_specialist_agents() {
        let cards = builtin_agent_cards();
        let no_embs: Vec<Option<Vec<f32>>> = vec![None; cards.len()];

        // 1. Forensics query
        let h1 = hybrid_rerank_cards("is this photo fake or deepfake edited?", &cards, None, &no_embs, true, 3);
        assert_eq!(h1[0].agent, "media_forensics");

        // 2. DBP translation query (no image)
        let h2 = hybrid_rerank_cards("terjemah teks inggeris ke bahasa melayu dbp", &cards, None, &no_embs, false, 3);
        assert_eq!(h2[0].agent, "dbp_translator");

        // 3. Restoration query with image
        let h3 = hybrid_rerank_cards("sharpen blurry faded yellow manuscript photo", &cards, None, &no_embs, true, 3);
        assert_eq!(h3[0].agent, "image_restoration");

        // 4. Dense cosine similarity boosts semantic match when embeddings are present
        let q_emb = vec![0.0, 1.0, 0.0];
        let mut fake_embs: Vec<Option<Vec<f32>>> = vec![Some(vec![1.0, 0.0, 0.0]); cards.len()];
        // Give face_biometrics (index 4) perfect semantic alignment
        fake_embs[4] = Some(vec![0.0, 1.0, 0.0]);
        let h4 = hybrid_rerank_cards("recognize this gentleman", &cards, Some(&q_emb), &fake_embs, true, 2);
        assert_eq!(h4[0].agent, "face_biometrics");
        assert!(h4[0].semantic_score > 0.99);
    }
}
