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
            description: "Read, transcribe, decode handwritten or printed Jawi script, classical Malay manuscript, hikayat, surat lama, papan tanda tulisan Jawi, akhbar Utusan Melayu, tukar tulisan Jawi ke Rumi DBP, Kraken HTR, unvocalized Jawi letters چ ڠ ڤ ݢ ۏ ڽ.".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:document_ocr".into(),
            kind: "specialist".into(),
            agent: "document_ocr".into(),
            default_action: "ocr_document".into(),
            description: "Extract printed text from PDF, scanned letter, form, borang rasmi, receipt, resit, table, jadual, English or Rumi document OCR using PyMuPDF ImageMagick PaddleOCR, Intelligent Document Processing IDP, Named Entity Recognition NER, OMR checkbox detection, W3C hOCR layout export.".into(),
            requires_image: true,
        },
        AgentCard {
            id: "specialist:dbp_translator".into(),
            kind: "specialist".into(),
            agent: "dbp_translator".into(),
            default_action: "translate_ms".into(),
            description: "Translate English to Standard Bahasa Melayu Malaysia DBP ms-MY, terjemah terjemahkan bahasa Melayu rasmi piawaian DBP, convert English caption, fix Indonesian language leakage (kantor, bisa, karena, formulir, kualitas, kebocoran bahasa Indonesia).".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:image_restoration".into(),
            kind: "specialist".into(),
            agent: "image_restoration".into(),
            default_action: "auto".into(),
            description: "Enhance, clean, sharpen, upscale 2x 4x blurry photo, pulihkan baiki gambar potret foto kabur rosak, yellowed faded manuscript cleaning, bersihkan kertas manuskrip lama kekuningan pudar pemuliharaan, remove stains flatten illumination, signboard ROI crop, restore blurry human face portrait CodeFormer, assess image quality damage conservation.".into(),
            requires_image: true,
        },
        AgentCard {
            id: "specialist:face_biometrics".into(),
            kind: "specialist".into(),
            agent: "face_biometrics".into(),
            default_action: "identify_faces".into(),
            description: "Identify person face in photo, siapa individu tokoh dalam gambar sejarah, cam kenal pasti wajah biometrik, biometric face recognition YuNet MobileFaceNet, detect human faces group photograph, search archival identity directory and reference photos.".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:media_forensics".into(),
            kind: "specialist".into(),
            agent: "media_forensics".into(),
            default_action: "detect_authenticity".into(),
            description: "Check if image is fake, edited, tampered, spliced, AI generated, deepfake, semak ketulenan gambar palsu diubah suai disunting dijana AI, authenticity forensics C2PA EXIF DQT ELA copy-move provenance, verify sahkan SHA-256 archive integrity integriti fail checksum.".into(),
            requires_image: false,
        },
        AgentCard {
            id: "specialist:archive_catalog".into(),
            kind: "specialist".into(),
            agent: "archive_catalog".into(),
            default_action: "search_documents".into(),
            description: "Search archived documents cross-script Rumi and Jawi, cari rekod dokumen simpanan katalog lokasi arkib merentas tulisan, list senarai identiti enrolled archival identities, check semak system health status kesihatan sistem.".into(),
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalQuery {
    pub id: String,
    pub category: String,
    pub query: String,
    pub expected_targets: Vec<String>,
    #[serde(default)]
    pub has_image: bool,
}

#[cfg(test)]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EvalMetrics {
    pub count: usize,
    pub recall_at_1: f64,
    pub recall_at_3: f64,
    pub recall_at_5: f64,
    pub mrr: f64,
    pub ndcg_at_5: f64,
}

/// Binary hit-rate Recall@K: 1.0 if any expected target appears within the top-K ranked IDs.
#[cfg(test)]
pub fn compute_recall_at_k(ranked_ids: &[String], expected: &[String], k: usize) -> f64 {
    if expected.is_empty() || k == 0 {
        return 0.0;
    }
    let exp_set: HashSet<&str> = expected.iter().map(String::as_str).collect();
    if ranked_ids.iter().take(k).any(|id| exp_set.contains(id.as_str())) {
        1.0
    } else {
        0.0
    }
}

/// Mean Reciprocal Rank (single query): 1 / rank of first relevant target (1-indexed), or 0.0 if absent.
#[cfg(test)]
pub fn compute_reciprocal_rank(ranked_ids: &[String], expected: &[String]) -> f64 {
    if expected.is_empty() {
        return 0.0;
    }
    let exp_set: HashSet<&str> = expected.iter().map(String::as_str).collect();
    for (idx, id) in ranked_ids.iter().enumerate() {
        if exp_set.contains(id.as_str()) {
            return 1.0 / ((idx + 1) as f64);
        }
    }
    0.0
}

/// Normalized Discounted Cumulative Gain at K (`NDCG@K`) with binary relevance.
#[cfg(test)]
pub fn compute_ndcg_at_k(ranked_ids: &[String], expected: &[String], k: usize) -> f64 {
    if expected.is_empty() || k == 0 {
        return 0.0;
    }
    let exp_set: HashSet<&str> = expected.iter().map(String::as_str).collect();
    let mut dcg = 0.0;
    for (idx, id) in ranked_ids.iter().take(k).enumerate() {
        if exp_set.contains(id.as_str()) {
            dcg += 1.0 / ((idx + 2) as f64).log2();
        }
    }
    let ideal_hits = exp_set.len().min(k);
    let mut idcg = 0.0;
    for idx in 0..ideal_hits {
        idcg += 1.0 / ((idx + 2) as f64).log2();
    }
    if idcg > 0.0 { dcg / idcg } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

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

    #[test]
    fn test_rag_retrieval_eval_50_metrics() {
        let eval_path = Path::new("data/eval/rag_retrieval_eval_50.json");
        let raw = std::fs::read_to_string(eval_path)
            .expect("data/eval/rag_retrieval_eval_50.json must exist");
        let queries: Vec<EvalQuery> =
            serde_json::from_str(&raw).expect("valid 50-query RAG eval JSON");
        assert_eq!(queries.len(), 50, "Evaluation dataset must contain exactly 50 queries");

        let cards = builtin_agent_cards();
        let use_live_embed = std::env::var("ARKIB_EVAL_LIVE_EMBED")
            .map(|v| v.trim() == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let rt = if use_live_embed {
            Some(tokio::runtime::Runtime::new().expect("tokio runtime for live embed eval"))
        } else {
            None
        };

        let card_embs: Vec<Option<Vec<f32>>> = if let Some(ref runtime) = rt {
            runtime.block_on(async {
                let mut out = Vec::with_capacity(cards.len());
                for c in &cards {
                    out.push(embed_text_cached(&c.description).await);
                }
                out
            })
        } else {
            vec![None; cards.len()]
        };

        let mut overall = EvalMetrics::default();
        let mut by_cat: BTreeMap<String, EvalMetrics> = BTreeMap::new();
        let mut missed_top1: Vec<(String, String, Vec<String>, Vec<String>)> = Vec::new();

        for q in &queries {
            let q_emb: Option<Vec<f32>> = if let Some(ref runtime) = rt {
                runtime.block_on(embed_text_cached(&q.query))
            } else {
                None
            };
            let hits = hybrid_rerank_cards(
                &q.query,
                &cards,
                q_emb.as_deref(),
                &card_embs,
                q.has_image,
                5,
            );
            let ranked_ids: Vec<String> = hits.into_iter().map(|h| h.id).collect();
            let r1 = compute_recall_at_k(&ranked_ids, &q.expected_targets, 1);
            let r3 = compute_recall_at_k(&ranked_ids, &q.expected_targets, 3);
            let r5 = compute_recall_at_k(&ranked_ids, &q.expected_targets, 5);
            let rr = compute_reciprocal_rank(&ranked_ids, &q.expected_targets);
            let ndcg5 = compute_ndcg_at_k(&ranked_ids, &q.expected_targets, 5);

            if r1 < 1.0 {
                missed_top1.push((
                    q.id.clone(),
                    q.query.clone(),
                    q.expected_targets.clone(),
                    ranked_ids.iter().take(3).cloned().collect(),
                ));
            }

            overall.count += 1;
            overall.recall_at_1 += r1;
            overall.recall_at_3 += r3;
            overall.recall_at_5 += r5;
            overall.mrr += rr;
            overall.ndcg_at_5 += ndcg5;

            let c = by_cat.entry(q.category.clone()).or_default();
            c.count += 1;
            c.recall_at_1 += r1;
            c.recall_at_3 += r3;
            c.recall_at_5 += r5;
            c.mrr += rr;
            c.ndcg_at_5 += ndcg5;
        }

        let finalize = |m: &mut EvalMetrics| {
            let n = m.count.max(1) as f64;
            m.recall_at_1 /= n;
            m.recall_at_3 /= n;
            m.recall_at_5 /= n;
            m.mrr /= n;
            m.ndcg_at_5 /= n;
        };
        finalize(&mut overall);
        for m in by_cat.values_mut() {
            finalize(m);
        }

        println!(
            "\n=== ArkibVision Hybrid RAG + RRF Retrieval Eval (n={}, mode={}) ===",
            overall.count,
            if use_live_embed { "live_nomic_embed" } else { "deterministic_bm25_rrf" }
        );
        println!(
            "{:<24} {:>4} {:>8} {:>8} {:>8} {:>8} {:>8}",
            "Category", "N", "R@1", "R@3", "R@5", "MRR", "NDCG@5"
        );
        for (cat, m) in &by_cat {
            println!(
                "{:<24} {:>4} {:>7.1}% {:>7.1}% {:>7.1}% {:>8.4} {:>8.4}",
                cat,
                m.count,
                m.recall_at_1 * 100.0,
                m.recall_at_3 * 100.0,
                m.recall_at_5 * 100.0,
                m.mrr,
                m.ndcg_at_5
            );
        }
        println!(
            "{:<24} {:>4} {:>7.1}% {:>7.1}% {:>7.1}% {:>8.4} {:>8.4}",
            "OVERALL",
            overall.count,
            overall.recall_at_1 * 100.0,
            overall.recall_at_3 * 100.0,
            overall.recall_at_5 * 100.0,
            overall.mrr,
            overall.ndcg_at_5
        );
        if !missed_top1.is_empty() {
            println!("Missed @1 ({}):", missed_top1.len());
            for (id, q, exp, got) in &missed_top1 {
                println!("  - {id}: expected={exp:?} got_top3={got:?} | query=\"{q}\"");
            }
        } else {
            println!("Missed @1: 0 (100% top-1 accuracy!)");
        }

        assert!(
            overall.recall_at_3 >= 0.90,
            "Recall@3 {:.4} below 0.90 threshold",
            overall.recall_at_3
        );
        assert!(
            overall.mrr >= 0.85,
            "MRR {:.4} below 0.85 threshold",
            overall.mrr
        );
        assert!(
            overall.ndcg_at_5 >= 0.85,
            "NDCG@5 {:.4} below 0.85 threshold",
            overall.ndcg_at_5
        );
    }

    // ---------------------------------------------------------------------------------------------
    // Held-out evaluation + ablation (lexical-only vs hashed-dense-only vs RRF fusion).
    // The held-out set (`rag_retrieval_heldout_40.json`) was written AFTER the agent cards were
    // frozen and the cards were NOT tuned against it. The "dense" side is an offline deterministic
    // hashed character-n-gram embedding (a weak proxy for `nomic-embed-text`), so the ablation is
    // reproducible without Ollama. Absolute numbers will differ with the live embedding model.
    // ---------------------------------------------------------------------------------------------

    fn fnv1a(s: &str) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in s.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    fn hashed_ngram_embedding(text: &str, dim: usize) -> Vec<f32> {
        let mut v = vec![0f32; dim];
        for tok in tokenize(text) {
            v[(fnv1a(&tok) as usize) % dim] += 1.0;
            let padded: Vec<char> = format!("^{tok}$").chars().collect();
            for w in padded.windows(3) {
                let g: String = w.iter().collect();
                v[(fnv1a(&g) as usize) % dim] += 0.5;
            }
        }
        for x in &mut v {
            if *x > 0.0 {
                *x = 1.0 + x.ln();
            }
        }
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            for x in &mut v {
                *x /= n;
            }
        }
        v
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum RetrievalSystem {
        LexicalOnly,
        DenseOnly,
        RrfFused,
    }

    impl RetrievalSystem {
        fn label(self) -> &'static str {
            match self {
                Self::LexicalOnly => "BM25/lexical only",
                Self::DenseOnly => "hashed dense only",
                Self::RrfFused => "RRF fusion",
            }
        }
    }

    fn rank_ids_for(
        system: RetrievalSystem,
        q: &EvalQuery,
        cards: &[AgentCard],
        card_embs: &[Option<Vec<f32>>],
    ) -> Vec<String> {
        let q_emb = hashed_ngram_embedding(&q.query, 512);
        match system {
            RetrievalSystem::LexicalOnly => {
                let none: Vec<Option<Vec<f32>>> = vec![None; cards.len()];
                hybrid_rerank_cards(&q.query, cards, None, &none, q.has_image, 5)
                    .into_iter()
                    .map(|h| h.id)
                    .collect()
            }
            RetrievalSystem::DenseOnly => {
                let mut scored: Vec<(f64, String)> = cards
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| q.has_image || !c.requires_image)
                    .map(|(i, c)| {
                        let s = card_embs
                            .get(i)
                            .and_then(|o| o.as_deref())
                            .map(|ce| cosine_similarity(&q_emb, ce))
                            .unwrap_or(0.0);
                        (s, c.id.clone())
                    })
                    .collect();
                scored.sort_by(|a, b| b.0.total_cmp(&a.0));
                scored.into_iter().take(5).map(|(_, id)| id).collect()
            }
            RetrievalSystem::RrfFused => {
                hybrid_rerank_cards(&q.query, cards, Some(&q_emb), card_embs, q.has_image, 5)
                    .into_iter()
                    .map(|h| h.id)
                    .collect()
            }
        }
    }

    fn score_queries(
        system: RetrievalSystem,
        queries: &[EvalQuery],
        cards: &[AgentCard],
        card_embs: &[Option<Vec<f32>>],
    ) -> (EvalMetrics, BTreeMap<String, EvalMetrics>, Vec<String>) {
        let mut overall = EvalMetrics::default();
        let mut by_cat: BTreeMap<String, EvalMetrics> = BTreeMap::new();
        let mut misses = Vec::new();
        for q in queries {
            let ids = rank_ids_for(system, q, cards, card_embs);
            let r1 = compute_recall_at_k(&ids, &q.expected_targets, 1);
            let r3 = compute_recall_at_k(&ids, &q.expected_targets, 3);
            let r5 = compute_recall_at_k(&ids, &q.expected_targets, 5);
            let rr = compute_reciprocal_rank(&ids, &q.expected_targets);
            let nd = compute_ndcg_at_k(&ids, &q.expected_targets, 5);
            if r1 < 1.0 {
                misses.push(format!(
                    "{} \"{}\" expected={:?} got_top3={:?}",
                    q.id,
                    q.query,
                    q.expected_targets,
                    ids.iter().take(3).collect::<Vec<_>>()
                ));
            }
            for m in [&mut overall, by_cat.entry(q.category.clone()).or_default()] {
                m.count += 1;
                m.recall_at_1 += r1;
                m.recall_at_3 += r3;
                m.recall_at_5 += r5;
                m.mrr += rr;
                m.ndcg_at_5 += nd;
            }
        }
        let fin = |m: &mut EvalMetrics| {
            let n = m.count.max(1) as f64;
            m.recall_at_1 /= n;
            m.recall_at_3 /= n;
            m.recall_at_5 /= n;
            m.mrr /= n;
            m.ndcg_at_5 /= n;
        };
        fin(&mut overall);
        for m in by_cat.values_mut() {
            fin(m);
        }
        (overall, by_cat, misses)
    }

    #[test]
    fn test_rag_heldout_ablation_lexical_vs_dense_vs_rrf() {
        let load = |p: &str| -> Vec<EvalQuery> {
            serde_json::from_str(&std::fs::read_to_string(p).expect("eval json exists"))
                .expect("valid eval json")
        };
        let dev = load("data/eval/rag_retrieval_eval_50.json");
        let held = load("data/eval/rag_retrieval_heldout_40.json");
        assert_eq!(held.len(), 40);

        let cards = builtin_agent_cards();
        let card_embs: Vec<Option<Vec<f32>>> = cards
            .iter()
            .map(|c| Some(hashed_ngram_embedding(&c.description, 512)))
            .collect();

        println!("\n=== Retrieval ablation (offline deterministic; dense = hashed char-ngram proxy) ===");
        println!(
            "{:<8} {:<20} {:>4} {:>7} {:>7} {:>7} {:>7} {:>7}",
            "Set", "System", "N", "R@1", "R@3", "R@5", "MRR", "NDCG@5"
        );
        let mut held_rrf = None;
        let mut held_lex = None;
        for (set_name, set) in [("dev-50", &dev), ("held-40", &held)] {
            for sys in [
                RetrievalSystem::LexicalOnly,
                RetrievalSystem::DenseOnly,
                RetrievalSystem::RrfFused,
            ] {
                let (m, by_cat, misses) = score_queries(sys, set, &cards, &card_embs);
                println!(
                    "{:<8} {:<20} {:>4} {:>6.1}% {:>6.1}% {:>6.1}% {:>7.3} {:>7.3}",
                    set_name,
                    sys.label(),
                    m.count,
                    m.recall_at_1 * 100.0,
                    m.recall_at_3 * 100.0,
                    m.recall_at_5 * 100.0,
                    m.mrr,
                    m.ndcg_at_5
                );
                if set_name == "held-40" && sys == RetrievalSystem::RrfFused {
                    println!("  held-out RRF per category:");
                    for (cat, cm) in &by_cat {
                        println!(
                            "    {:<18} n={:<2} R@1={:>5.1}% R@3={:>5.1}% MRR={:.3}",
                            cat,
                            cm.count,
                            cm.recall_at_1 * 100.0,
                            cm.recall_at_3 * 100.0,
                            cm.mrr
                        );
                    }
                    println!("  held-out RRF misses @1 ({}):", misses.len());
                    for m in &misses {
                        println!("    - {m}");
                    }
                    held_rrf = Some(m.clone());
                }
                if set_name == "held-40" && sys == RetrievalSystem::LexicalOnly {
                    held_lex = Some(m.clone());
                }
            }
        }
        let held_rrf = held_rrf.expect("held-out RRF scored");
        let held_lex = held_lex.expect("held-out lexical scored");
        // Regression floors (set from observed results with margin; NOT a claim of generalisation).
        assert!(held_rrf.recall_at_3 >= HELDOUT_RRF_RECALL3_FLOOR, "held-out RRF Recall@3 regressed: {:.3}", held_rrf.recall_at_3);
        assert!(held_rrf.mrr >= HELDOUT_RRF_MRR_FLOOR, "held-out RRF MRR regressed: {:.3}", held_rrf.mrr);
        // Fusion should not be worse than lexical-only on the held-out set.
        assert!(held_rrf.mrr + 1e-9 >= held_lex.mrr - 0.05, "RRF fusion materially worse than lexical-only");
    }

    const HELDOUT_RRF_RECALL3_FLOOR: f64 = 0.78;
    const HELDOUT_RRF_MRR_FLOOR: f64 = 0.68;
}
