//! Explicit LangGraph-Style Agent State Graph, Triage State Machine & Judge/Critic Node
//!
//! Provides typed graph states, deterministic triage transitions, rubric-based step judging
//! (`Accept` / `Retry` / `Replan`) with append-only JSONL verdict logging (`data/memory/judge_verdicts.jsonl`),
//! and parallel branch fan-out helpers while strictly preserving `#![forbid(unsafe_code)]`.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Explicit state machine for `smart_image_triage` so visual routing is inspectable and unit-testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TriageState {
    Init,
    LayoutInspect,
    SparseRoiCrop,
    ParallelDualTrack,
    SingleTrackOcr,
    BlurRestore,
    FaceBiometrics,
    JawiGraphicFallback,
    SceneDescribe,
    JudgeOutput,
    Done,
}

/// Signals observed during visual triage to drive pure deterministic state transitions.
#[derive(Debug, Clone, Copy, Default)]
pub struct TriageSignals {
    pub is_doc_dominant: bool,
    pub text_ratio: f64,
    pub is_natural_scene: bool,
    pub has_sparse_roi_crop: bool,
    pub laplacian_var: f64,
    pub face_count: u64,
    pub jawi_card_matched: bool,
}

/// Pure transition function for the `smart_image_triage` state machine.
pub fn next_triage_state(current: TriageState, sig: &TriageSignals) -> TriageState {
    match current {
        TriageState::Init => TriageState::LayoutInspect,
        TriageState::LayoutInspect => {
            if sig.is_doc_dominant {
                if sig.text_ratio < 0.40 {
                    TriageState::SparseRoiCrop
                } else {
                    TriageState::SingleTrackOcr
                }
            } else if sig.laplacian_var < 55.0 {
                TriageState::BlurRestore
            } else if sig.face_count > 0 {
                TriageState::FaceBiometrics
            } else {
                TriageState::JawiGraphicFallback
            }
        }
        TriageState::SparseRoiCrop => {
            if sig.has_sparse_roi_crop && sig.is_natural_scene && sig.text_ratio < 0.40 {
                TriageState::ParallelDualTrack
            } else {
                TriageState::SingleTrackOcr
            }
        }
        TriageState::JawiGraphicFallback => {
            if sig.jawi_card_matched {
                TriageState::JudgeOutput
            } else {
                TriageState::SceneDescribe
            }
        }
        TriageState::ParallelDualTrack
        | TriageState::SingleTrackOcr
        | TriageState::BlurRestore
        | TriageState::FaceBiometrics
        | TriageState::SceneDescribe => TriageState::JudgeOutput,
        TriageState::JudgeOutput => TriageState::Done,
        TriageState::Done => TriageState::Done,
    }
}

/// Judge / Critic node decision after evaluating a step's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum JudgeDecision {
    Accept {
        score: f64,
        reason: String,
    },
    Retry {
        score: f64,
        reason: String,
        hint: String,
    },
    Replan {
        score: f64,
        reason: String,
        fallback_node: String,
    },
}

/// Persistent audit record logged to `data/memory/judge_verdicts.jsonl` for offline judge evaluation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JudgeVerdictRecord {
    pub timestamp: u64,
    pub node: String,
    pub attempt: u8,
    pub max_attempts: u8,
    pub output_chars: usize,
    pub unknown_words: usize,
    pub total_words: usize,
    pub decision: JudgeDecision,
}

/// Shared state carried across nodes in a multi-step agent graph run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentGraphState {
    pub current_node: String,
    pub completed_nodes: Vec<String>,
    pub parallel_branches: Vec<String>,
    pub attempt: u8,
    pub max_attempts: u8,
    pub verdicts: Vec<JudgeVerdictRecord>,
}

impl AgentGraphState {
    pub fn new(entry_node: &str, max_attempts: u8) -> Self {
        Self {
            current_node: entry_node.to_string(),
            completed_nodes: Vec::new(),
            parallel_branches: Vec::new(),
            attempt: 1,
            max_attempts: max_attempts.max(1),
            verdicts: Vec::new(),
        }
    }

    pub fn mark_completed(&mut self, node: &str) {
        self.completed_nodes.push(node.to_string());
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Deterministic Judge / Critic rubric that scores a specialist node's output in `[0.0, 1.0]`
/// and decides whether to `Accept`, `Retry` (if budget remains), or `Replan` to a fallback node.
pub fn judge_step_output(
    node: &str,
    output_markdown: &str,
    attempt: u8,
    max_attempts: u8,
) -> JudgeVerdictRecord {
    let trimmed = output_markdown.trim();
    let output_chars = trimmed.chars().count();
    let total_words = trimmed.split_whitespace().count();
    let unknown_words = trimmed.matches("[Unknown word").count();

    let is_empty_or_stub = output_chars < 12
        || trimmed == "Imej telah dianalisis."
        || trimmed.starts_with('{') && trimmed.ends_with('}');

    let unk_ratio = if total_words > 0 {
        (unknown_words as f64) / (total_words as f64)
    } else {
        1.0
    };

    let decision = if is_empty_or_stub {
        if attempt < max_attempts {
            JudgeDecision::Retry {
                score: 0.10,
                reason: format!("Node '{node}' returned empty, stub, or raw JSON output ({output_chars} chars)"),
                hint: "Retry with secondary vision/OCR extractor or clean Markdown formatter".into(),
            }
        } else {
            JudgeDecision::Replan {
                score: 0.10,
                reason: format!("Node '{node}' exhausted retries ({attempt}/{max_attempts}) with empty/stub output"),
                fallback_node: "arkib_describe_scene".into(),
            }
        }
    } else if unknown_words > 0 && unk_ratio > 0.55 {
        let score = (1.0 - unk_ratio).clamp(0.15, 0.45);
        if attempt < max_attempts {
            JudgeDecision::Retry {
                score,
                reason: format!(
                    "High unknown-word ratio ({:.0}%, {unknown_words}/{total_words}) on '{node}'",
                    unk_ratio * 100.0
                ),
                hint: "Escalate to VLM or secondary OCR pass".into(),
            }
        } else {
            JudgeDecision::Accept {
                score,
                reason: format!(
                    "Accepted after max attempts ({attempt}/{max_attempts}); {unknown_words} words flagged for HITL review"
                ),
            }
        }
    } else {
        let score = (1.0 - (unk_ratio * 0.6)).clamp(0.65, 1.0);
        JudgeDecision::Accept {
            score: (score * 1000.0).round() / 1000.0,
            reason: format!(
                "Passed rubric ({output_chars} chars, {unknown_words} unknown words, attempt {attempt}/{max_attempts})"
            ),
        }
    };

    JudgeVerdictRecord {
        timestamp: unix_now(),
        node: node.to_string(),
        attempt,
        max_attempts,
        output_chars,
        unknown_words,
        total_words,
        decision,
    }
}

/// Append a judge verdict record to `data/memory/judge_verdicts.jsonl` for offline auditing.
pub fn log_judge_verdict(base: &Path, rec: &JudgeVerdictRecord) {
    let mem_dir = base.join("memory");
    if std::fs::create_dir_all(&mem_dir).is_err() {
        return;
    }
    let path = mem_dir.join("judge_verdicts.jsonl");
    if let Ok(line) = serde_json::to_string(rec)
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_triage_state_machine_transitions() {
        // 1. Mixed outdoor park signboard -> Init -> LayoutInspect -> SparseRoiCrop -> ParallelDualTrack -> JudgeOutput -> Done
        let sig_dual = TriageSignals {
            is_doc_dominant: true,
            text_ratio: 0.16,
            is_natural_scene: true,
            has_sparse_roi_crop: true,
            laplacian_var: 140.0,
            face_count: 1,
            jawi_card_matched: false,
        };
        let mut st = TriageState::Init;
        let mut path = vec![st];
        while st != TriageState::Done {
            st = next_triage_state(st, &sig_dual);
            path.push(st);
        }
        assert_eq!(
            path,
            vec![
                TriageState::Init,
                TriageState::LayoutInspect,
                TriageState::SparseRoiCrop,
                TriageState::ParallelDualTrack,
                TriageState::JudgeOutput,
                TriageState::Done,
            ]
        );

        // 2. Pure dense archival newspaper (text_ratio=0.72) -> SingleTrackOcr (never Dual-Track)
        let sig_doc = TriageSignals {
            is_doc_dominant: true,
            text_ratio: 0.72,
            is_natural_scene: false,
            has_sparse_roi_crop: false,
            laplacian_var: 110.0,
            face_count: 0,
            jawi_card_matched: false,
        };
        assert_eq!(
            next_triage_state(TriageState::LayoutInspect, &sig_doc),
            TriageState::SingleTrackOcr
        );

        // 3. Blurry non-document photo -> BlurRestore
        let sig_blur = TriageSignals {
            is_doc_dominant: false,
            laplacian_var: 28.0,
            ..Default::default()
        };
        assert_eq!(
            next_triage_state(TriageState::LayoutInspect, &sig_blur),
            TriageState::BlurRestore
        );

        // 4. Sharp non-document photo with faces -> FaceBiometrics
        let sig_face = TriageSignals {
            is_doc_dominant: false,
            laplacian_var: 180.0,
            face_count: 2,
            ..Default::default()
        };
        assert_eq!(
            next_triage_state(TriageState::LayoutInspect, &sig_face),
            TriageState::FaceBiometrics
        );
    }

    #[test]
    fn test_judge_node_accept_retry_and_replan() {
        // 1. Clean output -> Accept
        let ok = judge_step_output(
            "jawi_htr",
            "### Versi Bahasa Melayu\nAnjing adalah kawan baik manusia.",
            1,
            2,
        );
        assert!(matches!(ok.decision, JudgeDecision::Accept { score, .. } if score >= 0.95));

        // 2. Raw JSON or stub on attempt 1 of 2 -> Retry
        let retry = judge_step_output("document_ocr", "{\"raw\": true}", 1, 2);
        assert!(matches!(retry.decision, JudgeDecision::Retry { .. }));

        // 3. Exhausted attempts on stub -> Replan
        let replan = judge_step_output("document_ocr", "Imej telah dianalisis.", 2, 2);
        assert!(matches!(
            replan.decision,
            JudgeDecision::Replan { ref fallback_node, .. } if fallback_node == "arkib_describe_scene"
        ));
    }
}
