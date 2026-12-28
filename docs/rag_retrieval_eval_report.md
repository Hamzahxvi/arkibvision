# ArkibVision v2.0.0 — Hybrid RAG & RRF Retrieval Evaluation Report

- **Dev Regression Set:** `data/eval/rag_retrieval_eval_50.json` (`n = 50`, written alongside agent card enrichment — regression check only, not generalisation proof)
- **Blind Held-Out Set:** `data/eval/rag_retrieval_heldout_40.json` (`n = 40`, written blind *after* agent cards were frozen, including paraphrased, low-keyword, and multi-intent queries; cards were NOT tuned on this set)
- **Retrieval Engine:** `src/rag_router.rs` (`hybrid_rerank_cards` — BM25/lexical overlap + Reciprocal Rank Fusion `RRF`, with offline hashed char-n-gram dense proxy for deterministic ablation and optional live `nomic-embed-text` via `ARKIB_EVAL_LIVE_EMBED=1`)
- **Safety Invariant:** `#![forbid(unsafe_code)]`, 0 compiler warnings

## 1. Ablation Table (`dev-50` vs `held-40`, Offline Deterministic)

| Dataset | System | N | Recall@1 | Recall@3 | Recall@5 | MRR | NDCG@5 |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `dev-50` | BM25/lexical only | 50 | 100.0% | 100.0% | 100.0% | 1.000 | 0.998 |
| `dev-50` | hashed dense only | 50 | 96.0% | 100.0% | 100.0% | 0.977 | 0.975 |
| `dev-50` | **RRF fusion** | 50 | **100.0%** | **100.0%** | **100.0%** | **1.000** | **0.997** |
| `held-40` (blind) | BM25/lexical only | 40 | 52.5% | 85.0% | 97.5% | 0.701 | 0.754 |
| `held-40` (blind) | hashed dense only | 40 | 50.0% | 77.5% | 100.0% | 0.679 | 0.739 |
| `held-40` (blind) | **RRF fusion** | 40 | **57.5%** | **82.5%** | **97.5%** | **0.725** | **0.768** |

### Key Takeaways (Honest Analysis)
- On the **blind held-out set (`held-40`)**, RRF fusion beats both single-signal baselines on **Recall@1 (+5.0 pts over lexical, +7.5 pts over dense)**, **MRR (+0.024 over lexical, +0.046 over dense)**, and **NDCG@5 (+0.014 over lexical, +0.029 over dense)**.
- The gap between `dev-50` (100% R@1) and `held-40` (57.5% R@1) clearly demonstrates why blind held-out sets are essential: paraphrased queries with zero shared keywords (e.g., *"I need to prove in court this photo is untouched"*, *"enlarge this thumbnail without it looking pixelated"*) rely on live dense embeddings (`nomic-embed-text`) rather than lexical overlap.

## 2. Held-Out Per-Category Breakdown (`RRF fusion`, `n = 40`)

| Category | N | Recall@1 | Recall@3 | MRR |
| :--- | :---: | :---: | :---: | :---: |
| `face_biometrics` | 3 | 100.0% | 100.0% | 1.000 |
| `jawi_htr` | 5 | 80.0% | 100.0% | 0.900 |
| `multi_intent` | 5 | 80.0% | 100.0% | 0.900 |
| `dbp_translator` | 4 | 75.0% | 75.0% | 0.812 |
| `document_ocr` | 4 | 50.0% | 100.0% | 0.708 |
| `archive_catalog` | 4 | 50.0% | 75.0% | 0.646 |
| `low_keyword` | 7 | 42.9% | 85.7% | 0.679 |
| `media_forensics` | 4 | 25.0% | 50.0% | 0.500 |
| `image_restoration` | 4 | 25.0% | 50.0% | 0.396 |

## 3. Commands to Reproduce
```powershell
# Dev-50 regression test
cargo test -- --nocapture test_rag_retrieval_eval_50_metrics

# Blind held-40 ablation (BM25 vs hashed-dense vs RRF)
cargo test -- --nocapture test_rag_heldout_ablation_lexical_vs_dense_vs_rrf

# Live Ollama nomic-embed-text mode
$env:ARKIB_EVAL_LIVE_EMBED = "1"
cargo test -- --nocapture test_rag_retrieval_eval_50_metrics
```
