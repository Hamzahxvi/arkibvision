#![forbid(unsafe_code)]

//! Phase 3 Hybrid Two-Stage Semantic Multi-Intent Planner (`src/planner.rs`)
//!
//! Strictly separates **intent routing** from **hard security guardrails**:
//! - Security boundaries (privacy refusals, prompt-injection blocks, fail-closed Guest HMAC
//!   consent gates, and magic-byte/MIME file inspection) remain deterministic and unbypassable.
//! - Multi-intent natural-language routing uses a fast two-stage hybrid planner:
//!   1. **Stage 1 (Offline, <1ms):** Normalized bilingual (EN + BM) multi-clause prototype scoring
//!      into a structured `ExecutionPlan` (`Vec<PlanStep>`).
//!   2. **Stage 2 (Optional, `ARKIB_SEMANTIC_PLANNER=true`):** Structured JSON planning via local
//!      Ollama with strict enum validation and automatic deterministic fallback.

use crate::config::AppConfig;
use crate::memory::SkillStep;
use crate::orchestrator::{
    AccessRole, GUEST_CONSENT_TOKEN_TTL_SECS, GuestRequestContext, guest_consent_notice,
    is_executive_analysis_request, is_guest_face_identify_prompt, issue_guest_consent_token,
    sha256_file_hex, split_prompt_and_attached_doc, verify_guest_consent_token,
};
use crate::queue::QueueLane;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ─── Deterministic Magic-Byte & MIME File Inspection ────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedFileKind {
    Pdf,
    Docx,
    Xlsx,
    Csv,
    Tsv,
    ImageJpeg,
    ImagePng,
    ImageWebp,
    ImageBmp,
    ImageTiff,
    PlainText,
    Unknown,
}

impl DetectedFileKind {
    pub fn canonical_mime(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Docx => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            }
            Self::Xlsx => {
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            }
            Self::Csv => "text/csv",
            Self::Tsv => "text/tab-separated-values",
            Self::ImageJpeg => "image/jpeg",
            Self::ImagePng => "image/png",
            Self::ImageWebp => "image/webp",
            Self::ImageBmp => "image/bmp",
            Self::ImageTiff => "image/tiff",
            Self::PlainText => "text/plain",
            Self::Unknown => "application/octet-stream",
        }
    }

    pub fn default_extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::ImageJpeg => "jpg",
            Self::ImagePng => "png",
            Self::ImageWebp => "webp",
            Self::ImageBmp => "bmp",
            Self::ImageTiff => "tiff",
            Self::PlainText => "txt",
            Self::Unknown => "bin",
        }
    }

    pub fn is_image(self) -> bool {
        matches!(
            self,
            Self::ImageJpeg
                | Self::ImagePng
                | Self::ImageWebp
                | Self::ImageBmp
                | Self::ImageTiff
        )
    }

    pub fn is_spreadsheet(self) -> bool {
        matches!(self, Self::Xlsx | Self::Csv | Self::Tsv)
    }

    pub fn is_prose_document(self) -> bool {
        matches!(self, Self::Pdf | Self::Docx | Self::PlainText)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInspection {
    pub kind: DetectedFileKind,
    pub mime: String,
    pub detection_method: String,
    pub size_bytes: usize,
}

/// Inspects raw file bytes via magic-byte headers and OOXML ZIP structure first,
/// falling back to declared MIME / filename extension only for plain text / CSV / TSV.
/// Eliminates brittle comma-counting heuristics for binary `.docx`, `.xlsx`, `.pdf`, and images.
pub fn inspect_file_magic_and_mime(
    bytes: &[u8],
    filename: Option<&str>,
    declared_mime: Option<&str>,
) -> FileInspection {
    let size_bytes = bytes.len();

    // 1. Strict binary magic-byte inspection (cannot be spoofed by wrong filename or commas)
    if bytes.starts_with(b"%PDF-") || bytes.starts_with(b"%PDF") {
        return FileInspection {
            kind: DetectedFileKind::Pdf,
            mime: DetectedFileKind::Pdf.canonical_mime().to_string(),
            detection_method: "magic_bytes".to_string(),
            size_bytes,
        };
    }
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return FileInspection {
            kind: DetectedFileKind::ImagePng,
            mime: DetectedFileKind::ImagePng.canonical_mime().to_string(),
            detection_method: "magic_bytes".to_string(),
            size_bytes,
        };
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return FileInspection {
            kind: DetectedFileKind::ImageJpeg,
            mime: DetectedFileKind::ImageJpeg.canonical_mime().to_string(),
            detection_method: "magic_bytes".to_string(),
            size_bytes,
        };
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return FileInspection {
            kind: DetectedFileKind::ImageWebp,
            mime: DetectedFileKind::ImageWebp.canonical_mime().to_string(),
            detection_method: "magic_bytes".to_string(),
            size_bytes,
        };
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return FileInspection {
            kind: DetectedFileKind::ImageBmp,
            mime: DetectedFileKind::ImageBmp.canonical_mime().to_string(),
            detection_method: "magic_bytes".to_string(),
            size_bytes,
        };
    }
    if bytes.len() >= 4 && (&bytes[0..4] == b"II*\x00" || &bytes[0..4] == b"MM\x00*") {
        return FileInspection {
            kind: DetectedFileKind::ImageTiff,
            mime: DetectedFileKind::ImageTiff.canonical_mime().to_string(),
            detection_method: "magic_bytes".to_string(),
            size_bytes,
        };
    }

    // 2. ZIP/OOXML container inspection (`PK\x03\x04` / `PK\x05\x06`) -> inspect inner XML parts!
    if bytes.len() >= 4 && (&bytes[0..4] == b"PK\x03\x04" || &bytes[0..4] == b"PK\x05\x06") {
        if let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) {
            let mut has_word_doc = false;
            let mut has_xl_workbook = false;
            for i in 0..archive.len() {
                if let Ok(entry) = archive.by_index(i) {
                    let name = entry.name();
                    if name == "word/document.xml" || name.starts_with("word/") {
                        has_word_doc = true;
                        break;
                    }
                    if name == "xl/workbook.xml" || name.starts_with("xl/") {
                        has_xl_workbook = true;
                        break;
                    }
                }
            }
            if has_word_doc {
                return FileInspection {
                    kind: DetectedFileKind::Docx,
                    mime: DetectedFileKind::Docx.canonical_mime().to_string(),
                    detection_method: "magic_zip_ooxml".to_string(),
                    size_bytes,
                };
            }
            if has_xl_workbook {
                return FileInspection {
                    kind: DetectedFileKind::Xlsx,
                    mime: DetectedFileKind::Xlsx.canonical_mime().to_string(),
                    detection_method: "magic_zip_ooxml".to_string(),
                    size_bytes,
                };
            }
        }
        // Fallback if truncated/unreadable ZIP but MIME/filename specifies DOCX vs XLSX
        let mime_low = declared_mime.unwrap_or("").to_ascii_lowercase();
        let fname_low = filename.unwrap_or("").to_ascii_lowercase();
        if mime_low.contains("wordprocessingml") || fname_low.ends_with(".docx") {
            return FileInspection {
                kind: DetectedFileKind::Docx,
                mime: DetectedFileKind::Docx.canonical_mime().to_string(),
                detection_method: "zip_mime_hint".to_string(),
                size_bytes,
            };
        }
        if mime_low.contains("spreadsheetml") || fname_low.ends_with(".xlsx") {
            return FileInspection {
                kind: DetectedFileKind::Xlsx,
                mime: DetectedFileKind::Xlsx.canonical_mime().to_string(),
                detection_method: "zip_mime_hint".to_string(),
                size_bytes,
            };
        }
    }

    // 3. Text / CSV / TSV inspection using declared MIME & filename first, then UTF-8 validation
    let mime_low = declared_mime.unwrap_or("").trim().to_ascii_lowercase();
    let fname_low = filename.unwrap_or("").trim().to_ascii_lowercase();

    if mime_low == "text/csv" || fname_low.ends_with(".csv") {
        return FileInspection {
            kind: DetectedFileKind::Csv,
            mime: DetectedFileKind::Csv.canonical_mime().to_string(),
            detection_method: "mime_or_ext".to_string(),
            size_bytes,
        };
    }
    if mime_low == "text/tab-separated-values" || fname_low.ends_with(".tsv") {
        return FileInspection {
            kind: DetectedFileKind::Tsv,
            mime: DetectedFileKind::Tsv.canonical_mime().to_string(),
            detection_method: "mime_or_ext".to_string(),
            size_bytes,
        };
    }
    if mime_low == "application/pdf" || fname_low.ends_with(".pdf") {
        return FileInspection {
            kind: DetectedFileKind::Pdf,
            mime: DetectedFileKind::Pdf.canonical_mime().to_string(),
            detection_method: "mime_or_ext".to_string(),
            size_bytes,
        };
    }
    if mime_low.contains("wordprocessingml") || fname_low.ends_with(".docx") {
        return FileInspection {
            kind: DetectedFileKind::Docx,
            mime: DetectedFileKind::Docx.canonical_mime().to_string(),
            detection_method: "mime_or_ext".to_string(),
            size_bytes,
        };
    }
    if mime_low.contains("spreadsheetml") || fname_low.ends_with(".xlsx") {
        return FileInspection {
            kind: DetectedFileKind::Xlsx,
            mime: DetectedFileKind::Xlsx.canonical_mime().to_string(),
            detection_method: "mime_or_ext".to_string(),
            size_bytes,
        };
    }

    if let Ok(text) = std::str::from_utf8(bytes) {
        // Only treat raw UTF-8 text as CSV/TSV when MIME/ext didn't declare prose and text passes strict tabular check
        if !text.trim().is_empty()
            && !fname_low.ends_with(".txt")
            && !fname_low.ends_with(".md")
            && !fname_low.ends_with(".json")
            && crate::orchestrator::looks_like_spreadsheet_text(text)
        {
            return FileInspection {
                kind: DetectedFileKind::Csv,
                mime: DetectedFileKind::Csv.canonical_mime().to_string(),
                detection_method: "utf8_tabular_verified".to_string(),
                size_bytes,
            };
        }
        return FileInspection {
            kind: DetectedFileKind::PlainText,
            mime: DetectedFileKind::PlainText.canonical_mime().to_string(),
            detection_method: "utf8_text".to_string(),
            size_bytes,
        };
    }

    FileInspection {
        kind: DetectedFileKind::Unknown,
        mime: DetectedFileKind::Unknown.canonical_mime().to_string(),
        detection_method: "unknown".to_string(),
        size_bytes,
    }
}

// ─── Structured PlanStep & ExecutionPlan ────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStep {
    IdentifyFace,
    DescribeVisual,
    OcrDocument,
    HtrManuscript,
    RestorePhoto,
    CheckAuthenticity,
    AssessQuality,
    TranslateMsMy,
    TranslateEn,
    SearchArchive,
    AnalyzeDocument,
}

impl PlanStep {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IdentifyFace => "identify_face",
            Self::DescribeVisual => "describe_visual",
            Self::OcrDocument => "ocr_document",
            Self::HtrManuscript => "htr_manuscript",
            Self::RestorePhoto => "restore_photo",
            Self::CheckAuthenticity => "check_authenticity",
            Self::AssessQuality => "assess_quality",
            Self::TranslateMsMy => "translate_ms_my",
            Self::TranslateEn => "translate_en",
            Self::SearchArchive => "search_archive",
            Self::AnalyzeDocument => "analyze_document",
        }
    }

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "identify_face" | "face_id" | "face_biometrics" => Some(Self::IdentifyFace),
            "describe_visual" | "holistic_image_analysis" | "describe" => {
                Some(Self::DescribeVisual)
            }
            "ocr_document" | "document_ocr" | "ocr" => Some(Self::OcrDocument),
            "htr_manuscript" | "jawi_htr" | "htr" => Some(Self::HtrManuscript),
            "restore_photo" | "image_restoration" | "restore" => Some(Self::RestorePhoto),
            "check_authenticity" | "check_auth" | "media_forensics" | "forensics" => {
                Some(Self::CheckAuthenticity)
            }
            "assess_quality" | "assess_conservation" | "quality" => Some(Self::AssessQuality),
            "translate_ms_my" | "translate_ms" | "translate_bm" | "dbp_translate" => {
                Some(Self::TranslateMsMy)
            }
            "translate_en" | "translate_english" => Some(Self::TranslateEn),
            "search_archive" | "archive_catalog" | "search" => Some(Self::SearchArchive),
            "analyze_document" | "document_qa" | "document_idp" => Some(Self::AnalyzeDocument),
            _ => None,
        }
    }

    pub fn is_biometric(self) -> bool {
        matches!(self, Self::IdentifyFace)
    }

    pub fn requires_image(self) -> bool {
        matches!(
            self,
            Self::DescribeVisual
                | Self::OcrDocument
                | Self::RestorePhoto
                | Self::CheckAuthenticity
                | Self::AssessQuality
        )
    }

    /// Maps each plan step to its Phase 3 split worker queue lane (`cpu` vs `gpu`)
    /// so heavy GPU models (`qwen3-vl:4b`, `TranslateGemma`, upscaling) never thrash CPU workers.
    pub fn queue_lane(self) -> QueueLane {
        match self {
            Self::DescribeVisual
            | Self::TranslateMsMy
            | Self::TranslateEn
            | Self::RestorePhoto => QueueLane::Gpu,
            Self::IdentifyFace
            | Self::OcrDocument
            | Self::HtrManuscript
            | Self::CheckAuthenticity
            | Self::AssessQuality
            | Self::SearchArchive
            | Self::AnalyzeDocument => QueueLane::Cpu,
        }
    }

    /// Canonical execution priority so multi-intent plans run in logical pipeline order:
    /// 1. `RestorePhoto` (pre-enhances image for downstream OCR/HTR/visual steps)
    /// 2. `HtrManuscript` / `OcrDocument` / `DescribeVisual` / `AnalyzeDocument`
    /// 3. `IdentifyFace` (after consent gate check at plan entry!)
    /// 4. `CheckAuthenticity` (always inspects original uploaded image!)
    /// 5. `AssessQuality`
    /// 6. `TranslateMsMy` / `TranslateEn` (translates extracted text/caption last)
    /// 7. `SearchArchive`
    fn execution_order(self) -> u8 {
        match self {
            Self::RestorePhoto => 10,
            Self::HtrManuscript => 20,
            Self::OcrDocument => 22,
            Self::AnalyzeDocument => 24,
            Self::DescribeVisual => 26,
            Self::IdentifyFace => 30,
            Self::CheckAuthenticity => 40,
            Self::AssessQuality => 50,
            Self::TranslateMsMy => 60,
            Self::TranslateEn => 61,
            Self::SearchArchive => 70,
        }
    }

    pub fn to_skill_step(
        self,
        restoration_mode: Option<&str>,
        has_image: bool,
        is_executive_doc: bool,
        is_explicit_idp: bool,
    ) -> SkillStep {
        match self {
            Self::RestorePhoto => {
                let mode = restoration_mode.unwrap_or("auto");
                SkillStep {
                    agent: "image_restoration".into(),
                    action: mode.into(),
                    params: json!({ "mode": mode }),
                }
            }
            Self::HtrManuscript => SkillStep {
                agent: "jawi_htr".into(),
                action: "decode_jawi".into(),
                params: json!({}),
            },
            Self::OcrDocument => SkillStep {
                agent: "document_ocr".into(),
                action: "ocr_document".into(),
                params: json!({}),
            },
            Self::DescribeVisual => SkillStep {
                agent: "holistic_image_analysis".into(),
                action: "multimodal_breakdown".into(),
                params: json!({}),
            },
            Self::IdentifyFace => SkillStep {
                agent: "face_biometrics".into(),
                action: if has_image {
                    "identify_faces"
                } else {
                    "search_identity"
                }
                .into(),
                params: json!({}),
            },
            Self::CheckAuthenticity => SkillStep {
                agent: "media_forensics".into(),
                action: "detect_authenticity".into(),
                params: json!({}),
            },
            Self::AssessQuality => SkillStep {
                agent: "image_restoration".into(),
                action: "assess_conservation".into(),
                params: json!({}),
            },
            Self::TranslateMsMy => SkillStep {
                agent: "dbp_translator".into(),
                action: "translate_ms".into(),
                params: json!({ "target_language": "ms" }),
            },
            Self::TranslateEn => SkillStep {
                agent: "dbp_translator".into(),
                action: "translate_en".into(),
                params: json!({ "target_language": "en" }),
            },
            Self::SearchArchive => SkillStep {
                agent: "archive_catalog".into(),
                action: "search_documents".into(),
                params: json!({}),
            },
            Self::AnalyzeDocument => {
                if is_explicit_idp {
                    SkillStep {
                        agent: "document_idp".into(),
                        action: "analyze_attached_doc".into(),
                        params: json!({}),
                    }
                } else {
                    SkillStep {
                        agent: "document_qa".into(),
                        action: if is_executive_doc {
                            "executive_doc_analysis"
                        } else {
                            "grounded_doc_qa"
                        }
                        .into(),
                        params: json!({}),
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannerStage {
    HybridPrototype,
    SemanticOllama,
    DeterministicFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepScore {
    pub step: PlanStep,
    pub score: f64,
    pub matched_clause: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub task_id: String,
    pub stage: PlannerStage,
    pub steps: Vec<PlanStep>,
    pub step_scores: Vec<StepScore>,
    pub restoration_mode: Option<String>,
    pub requires_biometric_consent: bool,
    pub reasoning: String,
}

impl ExecutionPlan {
    pub fn step_names(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.as_str().to_string()).collect()
    }

    pub fn contains_biometric(&self) -> bool {
        self.steps.iter().any(|s| s.is_biometric())
    }

    pub fn target_queue_lane(&self) -> QueueLane {
        if self.steps.iter().any(|s| s.queue_lane() == QueueLane::Gpu) {
            QueueLane::Gpu
        } else {
            QueueLane::Cpu
        }
    }

    /// Converts this structured Phase 3 plan into `orchestrator::ExecutionPlan` for execution.
    pub fn to_orchestrator_plan(
        &self,
        has_image: bool,
        prompt_only: &str,
    ) -> crate::orchestrator::ExecutionPlan {
        let low = prompt_only.to_ascii_lowercase();
        let has_ner_word = low
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == "ner");
        let is_explicit_idp = (low.contains("idp")
            || has_ner_word
            || low.contains("named entity")
            || low.contains("entiti")
            || low.contains("hocr"))
            && !low.contains("ringkas")
            && !low.contains("summar")
            && !low.contains("translate")
            && !low.contains("terjemah");
        let is_executive_doc = is_executive_analysis_request(prompt_only);

        let steps: Vec<SkillStep> = self
            .steps
            .iter()
            .map(|st| {
                st.to_skill_step(
                    self.restoration_mode.as_deref(),
                    has_image,
                    is_executive_doc,
                    is_explicit_idp,
                )
            })
            .collect();

        let router_layer = match self.stage {
            PlannerStage::HybridPrototype => "phase3_hybrid_prototype",
            PlannerStage::SemanticOllama => "phase3_semantic_ollama",
            PlannerStage::DeterministicFallback => "phase3_deterministic_fallback",
        }
        .to_string();

        crate::orchestrator::ExecutionPlan {
            task_id: self.task_id.clone(),
            router_layer,
            steps,
            reasoning: self.reasoning.clone(),
        }
    }
}

// ─── Fail-Closed Guest Consent Challenge (Multi-Step Gate) ──────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConsentChallenge {
    pub token: String,
    pub consent_version: String,
    pub image_sha256: String,
    pub ttl_secs: u64,
    pub message: String,
}

/// Fail-closed multi-step biometric consent check:
/// If `ctx.role == AccessRole::Guest` and ANY step in `plan` is `PlanStep::IdentifyFace`,
/// verifies the HMAC-SHA256 consent token bound to `image_sha256` BEFORE any step runs.
/// Returns `Err(ConsentChallenge)` when consent is missing, invalid, tampered, expired, or
/// bound to a different image.
pub fn enforce_plan_guest_consent(
    plan: &ExecutionPlan,
    ctx: &GuestRequestContext,
    image_path: Option<&str>,
    is_en: bool,
) -> Result<(), ConsentChallenge> {
    if ctx.role == AccessRole::Staff || !plan.contains_biometric() {
        return Ok(());
    }

    let img_sha = image_path
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .and_then(|p| sha256_file_hex(Path::new(p)));

    if let (Some(tok), Some(sha)) = (ctx.consent_token.as_deref(), img_sha.as_deref())
        && verify_guest_consent_token(tok, sha).is_ok()
    {
        return Ok(());
    }

    // Fail closed: issue a fresh server-signed consent challenge bound to this image hash
    let sha_for_token = img_sha.unwrap_or_else(|| "no_image_attached".to_string());
    let token = issue_guest_consent_token(&sha_for_token, "v1");
    let message = guest_consent_notice(is_en);
    Err(ConsentChallenge {
        token,
        consent_version: "v1".to_string(),
        image_sha256: sha_for_token,
        ttl_secs: GUEST_CONSENT_TOKEN_TTL_SECS,
        message,
    })
}

// ─── Stage 1: Fast Normalized Intent Prototype Scoring ──────────────────────

struct IntentPrototype {
    step: PlanStep,
    strong_phrases: &'static [&'static str],
    prototype_sentences: &'static [&'static str],
}

const INTENT_PROTOTYPES: &[IntentPrototype] = &[
    IntentPrototype {
        step: PlanStep::RestorePhoto,
        strong_phrases: &[
            "restore",
            "pulih",
            "pulihkan",
            "enhance",
            "upscale",
            "super-resolution",
            "super resolution",
            "real-esrgan",
            "sharpen",
            "tajamkan",
            "clean this",
            "clean the",
            "bersihkan",
            "baik pulih",
            "4x",
            "4×",
            "2x",
            "2×",
            "denoise",
            "deblur",
            "fix faded",
        ],
        prototype_sentences: &[
            "restore this photo and enhance clarity",
            "clean this faded manuscript image",
            "upscale image super resolution sharpen",
            "pulihkan foto lama dan tingkatkan kualiti gambar",
            "tajamkan gambar kabur dan bersihkan kotoran",
        ],
    },
    IntentPrototype {
        step: PlanStep::CheckAuthenticity,
        strong_phrases: &[
            "ai-generated",
            "ai generated",
            "authenticity",
            "authentic",
            "ketulenan",
            "forensic",
            "forensik",
            "tamper",
            "tampered",
            "manipulated",
            "fake photo",
            "deepfake",
            "tanda ai",
            "suntingan ai",
            "kesan suntingan",
            "semak ketulenan",
            "check authenticity",
            "is it ai",
            "is this ai",
        ],
        prototype_sentences: &[
            "check if this photo is ai generated or tampered",
            "verify image authenticity and run forensics analysis",
            "semak ketulenan imej dan kesan suntingan ai",
            "adakah gambar ini dijana ai atau palsu",
        ],
    },
    IntentPrototype {
        step: PlanStep::AssessQuality,
        strong_phrases: &[
            "assess quality",
            "assess image quality",
            "image quality",
            "document quality",
            "conservation",
            "pemuliharaan",
            "nilai kualiti",
            "kualiti imej",
            "kualiti foto",
            "check blur",
            "check damage",
            "tahap kerosakan",
            "kerosakan fizikal",
            "resolution check",
        ],
        prototype_sentences: &[
            "assess image quality resolution blur lighting and damage",
            "evaluate archival conservation condition and fading",
            "nilai kualiti imej kejelasan pencahayaan dan kerosakan",
        ],
    },
    IntentPrototype {
        step: PlanStep::HtrManuscript,
        strong_phrases: &[
            "jawi",
            "manuskrip",
            "manuscript",
            "transliterate",
            "transliterasi",
            "rumikan",
            "baca jawi",
            "read jawi",
            "tukar jawi",
            "kraken",
            "handwritten jawi",
            "tulisan jawi",
        ],
        prototype_sentences: &[
            "read and transliterate jawi manuscript into rumi",
            "baca tulisan jawi dalam manuskrip sejarah",
            "transkripsi teks jawi lama ke rumi standard",
        ],
    },
    IntentPrototype {
        step: PlanStep::OcrDocument,
        strong_phrases: &[
            "run ocr",
            "ocr",
            "extract text",
            "extract the text",
            "extract all visible text",
            "read the text",
            "read text",
            "transcribe",
            "transkripsi",
            "ekstrak teks",
            "keluarkan teks",
            "baca teks",
        ],
        prototype_sentences: &[
            "extract all visible printed text from this image using ocr",
            "read and transcribe document text on page",
            "baca dan ekstrak semua teks daripada imej dokumen",
        ],
    },
    IntentPrototype {
        step: PlanStep::TranslateMsMy,
        strong_phrases: &[
            "to bahasa malaysia",
            "into bahasa malaysia",
            "ke bahasa malaysia",
            "to bahasa melayu",
            "into bahasa melayu",
            "ke bahasa melayu",
            "to malay",
            "into malay",
            "in malay",
            "in bahasa malaysia",
            "in bahasa melayu",
            "ke bm",
            "to bm",
            "terjemah",
            "terjemahkan",
            "translate the caption to bahasa",
            "translate to ms",
            "dbp",
        ],
        prototype_sentences: &[
            "translate the caption to bahasa malaysia standard dbp",
            "terjemahkan teks ke bahasa melayu malaysia",
            "translate text into malay language",
        ],
    },
    IntentPrototype {
        step: PlanStep::TranslateEn,
        strong_phrases: &[
            "to english",
            "into english",
            "in english",
            "ke bahasa inggeris",
            "ke inggeris",
            "bahasa inggeris",
            "english translation",
        ],
        prototype_sentences: &[
            "translate this text into formal english",
            "terjemahkan teks ini ke bahasa inggeris",
        ],
    },
    IntentPrototype {
        step: PlanStep::IdentifyFace,
        strong_phrases: &[
            "who is this",
            "who's this",
            "who is in",
            "identify this person",
            "identify the person",
            "identify face",
            "identify faces",
            "recognize face",
            "recognise face",
            "face id",
            "biometric",
            "siapa ini",
            "siapa dalam",
            "siapakah ini",
            "kenal pasti wajah",
            "kenal pasti individu",
            "cam wajah",
            "cam individu",
        ],
        prototype_sentences: &[
            "identify who is the person in this photograph",
            "run biometric face identification on this portrait",
            "siapa individu dalam gambar ini kenal pasti wajah",
        ],
    },
    IntentPrototype {
        step: PlanStep::DescribeVisual,
        strong_phrases: &[
            "describe this",
            "describe the image",
            "describe photo",
            "what is in this",
            "what is this",
            "archival caption",
            "archival tags",
            "visual detail",
            "terangkan gambar",
            "terangkan imej",
            "terangkan foto",
            "huraikan gambar",
            "huraikan imej",
            "apa dalam gambar",
        ],
        prototype_sentences: &[
            "describe this photograph and generate an archival caption",
            "explain the visual scene architecture and setting",
            "terangkan perincian visual dan konteks gambar ini",
        ],
    },
    IntentPrototype {
        step: PlanStep::SearchArchive,
        strong_phrases: &[
            "search archive",
            "search document",
            "search records",
            "cari rekod",
            "cari dokumen",
            "cari arkib",
            "find archive",
            "senarai identiti",
        ],
        prototype_sentences: &[
            "search national archives catalog documents and records",
            "cari rekod dan dokumen dalam katalog arkib negara",
        ],
    },
];

fn tokenize_normalized(s: &str) -> Vec<String> {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .map(str::trim)
        .filter(|t| t.len() >= 2)
        .map(str::to_string)
        .collect()
}

fn split_prompt_clauses(prompt: &str) -> Vec<String> {
    let mut normalized = prompt.replace(['\n', ';', '+'], " | ");
    for sep in [
        ", and ",
        ", dan ",
        ", then ",
        ", kemudian ",
        " and then ",
        " dan kemudian ",
        " and ",
        " dan ",
        " then ",
        " kemudian ",
        " lalu ",
        " serta ",
        " & ",
        ",",
    ] {
        normalized = replace_case_insensitive_ascii(&normalized, sep, " | ");
    }
    let mut clauses: Vec<String> = normalized
        .split('|')
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .collect();
    let full = prompt.trim();
    if !full.is_empty() && !clauses.iter().any(|c| c.eq_ignore_ascii_case(full)) {
        clauses.push(full.to_string());
    }
    clauses
}

fn replace_case_insensitive_ascii(haystack: &str, needle: &str, replacement: &str) -> String {
    let h_low = haystack.to_ascii_lowercase();
    let n_low = needle.to_ascii_lowercase();
    if n_low.is_empty() || !h_low.contains(&n_low) || h_low.len() != haystack.len() {
        return haystack.to_string();
    }
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0;
    while let Some(pos) = h_low[cursor..].find(&n_low) {
        let abs = cursor + pos;
        out.push_str(&haystack[cursor..abs]);
        out.push_str(replacement);
        cursor = abs + n_low.len();
    }
    out.push_str(&haystack[cursor..]);
    out
}

fn token_cosine_similarity(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut fa: HashMap<&str, f64> = HashMap::new();
    let mut fb: HashMap<&str, f64> = HashMap::new();
    for t in a {
        *fa.entry(t.as_str()).or_insert(0.0) += 1.0;
    }
    for t in b {
        *fb.entry(t.as_str()).or_insert(0.0) += 1.0;
    }
    let mut dot = 0.0;
    for (k, va) in &fa {
        if let Some(vb) = fb.get(k) {
            dot += va * vb;
        }
    }
    let na: f64 = fa.values().map(|v| v * v).sum::<f64>().sqrt();
    let nb: f64 = fb.values().map(|v| v * v).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        (dot / (na * nb)).clamp(0.0, 1.0)
    }
}

fn score_clause_against_prototype(clause: &str, proto: &IntentPrototype) -> f64 {
    let low = clause.to_ascii_lowercase();
    let mut phrase_score: f64 = 0.0;
    for phrase in proto.strong_phrases {
        if low.contains(phrase) {
            // Longer multi-word phrases get slightly higher confidence
            let boost = if phrase.contains(' ') || phrase.len() >= 8 {
                0.92
            } else {
                0.82
            };
            phrase_score = phrase_score.max(boost);
        }
    }
    let clause_tokens = tokenize_normalized(&low);
    let mut sim_score: f64 = 0.0;
    for sent in proto.prototype_sentences {
        let sent_tokens = tokenize_normalized(sent);
        let sim = token_cosine_similarity(&clause_tokens, &sent_tokens);
        sim_score = sim_score.max(sim);
    }
    // Combined normalized score in [0.0, 1.0]
    (phrase_score.max(sim_score * 0.95) + (phrase_score * sim_score * 0.08)).min(1.0)
}

fn infer_restoration_mode(prompt_low: &str) -> String {
    if prompt_low.contains("super-resolution")
        || prompt_low.contains("super resolution")
        || prompt_low.contains("4x")
        || prompt_low.contains("4×")
        || prompt_low.contains("real-esrgan")
        || prompt_low.contains("tajamkan lagi")
    {
        "ai_upscale_4x".to_string()
    } else if prompt_low.contains("face") || prompt_low.contains("wajah") {
        "face_restore".to_string()
    } else if prompt_low.contains("jawi")
        || prompt_low.contains("manuskrip")
        || prompt_low.contains("manuscript")
    {
        "jawi_manuscript".to_string()
    } else if prompt_low.contains("2x") || prompt_low.contains("2×") {
        "ai_upscale_2x".to_string()
    } else {
        "auto".to_string()
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Fast Stage 1 hybrid prototype planner (~<1ms, zero network, offline-safe).
/// Supports multi-intent prompts cleanly while honoring file inspection and attachment state.
pub fn plan_hybrid_local(
    user_text: &str,
    has_image: bool,
    file_inspection: Option<&FileInspection>,
) -> ExecutionPlan {
    let task_id = format!("plan_{}", unix_now());
    let (prompt_only, attached_doc) = split_prompt_and_attached_doc(user_text);
    let has_attached_doc = attached_doc.is_some()
        || file_inspection.is_some_and(|fi| fi.kind.is_prose_document() || fi.kind.is_spreadsheet());
    let effective_has_image =
        has_image || file_inspection.is_some_and(|fi| fi.kind.is_image());
    let low = prompt_only.to_ascii_lowercase();

    // 1. Attached non-image document (.pdf, .docx, .xlsx, .csv, .txt) verified by magic bytes/MIME
    if has_attached_doc && !effective_has_image {
        let prompt_has_jawi = prompt_only
            .chars()
            .any(|c| ('\u{0600}'..='\u{077F}').contains(&c));
        if !prompt_has_jawi {
            return ExecutionPlan {
                task_id,
                stage: PlannerStage::HybridPrototype,
                steps: vec![PlanStep::AnalyzeDocument],
                step_scores: vec![StepScore {
                    step: PlanStep::AnalyzeDocument,
                    score: 0.99,
                    matched_clause: file_inspection
                        .map(|f| format!("file:{}", f.mime))
                        .unwrap_or_else(|| "attached_document".to_string()),
                }],
                restoration_mode: None,
                requires_biometric_consent: false,
                reasoning: "Attached non-image document verified via magic-byte/MIME inspection -> analyze_document".into(),
            };
        }
    }

    // 2. Score all clauses against bilingual intent prototypes
    let clauses = split_prompt_clauses(&prompt_only);
    let mut best_per_step: HashMap<PlanStep, (f64, String)> = HashMap::new();

    for clause in &clauses {
        for proto in INTENT_PROTOTYPES {
            let s = score_clause_against_prototype(clause, proto);
            if s >= 0.50 {
                let entry = best_per_step
                    .entry(proto.step)
                    .or_insert_with(|| (0.0, String::new()));
                if s > entry.0 {
                    *entry = (s, clause.clone());
                }
            }
        }
    }

    // Explicit Jawi Unicode script inside prompt -> HtrManuscript
    if prompt_only
        .chars()
        .any(|c| ('\u{0600}'..='\u{077F}').contains(&c))
    {
        best_per_step.insert(
            PlanStep::HtrManuscript,
            (0.98, "jawi_unicode_script".to_string()),
        );
    }

    // Explicit biometric face prompt consistency with Guest/Staff face detector
    if is_guest_face_identify_prompt(&prompt_only) {
        best_per_step.insert(
            PlanStep::IdentifyFace,
            (0.96, prompt_only.trim().to_string()),
        );
    }

    // Explicit bare "translate" without specifying target language defaults to TranslateMsMy
    // unless English was requested.
    if (low.contains("translate") || low.contains("terjemah"))
        && !best_per_step.contains_key(&PlanStep::TranslateEn)
        && !best_per_step.contains_key(&PlanStep::TranslateMsMy)
    {
        best_per_step.insert(
            PlanStep::TranslateMsMy,
            (0.84, "translate_default_ms_my".to_string()),
        );
    }

    // Anti-confusion guardrails:
    // (a) If TranslateEn was matched with strong score, don't also emit TranslateMsMy unless explicitly bilingual
    if best_per_step.contains_key(&PlanStep::TranslateEn)
        && !low.contains("bahasa malaysia")
        && !low.contains("bahasa melayu")
        && !low.contains("to malay")
        && !low.contains("ke bm")
    {
        best_per_step.remove(&PlanStep::TranslateMsMy);
    }
    // (b) If HtrManuscript is selected, don't duplicate with generic OcrDocument
    if best_per_step.contains_key(&PlanStep::HtrManuscript) {
        best_per_step.remove(&PlanStep::OcrDocument);
    }
    // (c) Explicit 4x AI super-resolution ("AI super-resolution", "4x") should NOT falsely trigger CheckAuthenticity
    let explicit_sr_only = (low.contains("super-resolution")
        || low.contains("super resolution")
        || low.contains("real-esrgan"))
        && !low.contains("authentic")
        && !low.contains("ketulenan")
        && !low.contains("ai-generated")
        && !low.contains("ai generated")
        && !low.contains("tamper")
        && !low.contains("forens");
    if explicit_sr_only {
        best_per_step.remove(&PlanStep::CheckAuthenticity);
    }
    // (d) Remove image-only steps when no image is attached (unless referencing a prior uploaded image)
    let refers_prior_img = crate::orchestrator::is_last_uploaded_image_followup(&prompt_only);
    if !effective_has_image && !refers_prior_img {
        best_per_step.retain(|step, _| !step.requires_image());
    }
    // (e) If specialized image steps exist (Restore/IdentifyFace/Htr/Ocr/Auth/Quality), drop low-confidence DescribeVisual
    let has_specific_img_step = best_per_step.keys().any(|k| {
        matches!(
            k,
            PlanStep::RestorePhoto
                | PlanStep::IdentifyFace
                | PlanStep::HtrManuscript
                | PlanStep::OcrDocument
                | PlanStep::CheckAuthenticity
                | PlanStep::AssessQuality
        )
    });
    if has_specific_img_step {
        let explicit_describe_clause = low.contains("describe")
            || low.contains("terangkan gambar")
            || low.contains("terangkan imej")
            || low.contains("huraikan gambar");
        if !explicit_describe_clause {
            best_per_step.remove(&PlanStep::DescribeVisual);
        }
    }
    // (f) Drop AssessQuality if RestorePhoto was requested without an explicit quality clause
    if best_per_step.contains_key(&PlanStep::RestorePhoto)
        && best_per_step.contains_key(&PlanStep::AssessQuality)
        && !(low.contains("assess")
            || low.contains("nilai kualiti")
            || low.contains("kualiti imej")
            || low.contains("conservation")
            || low.contains("pemuliharaan")
            || low.contains("quality"))
    {
        best_per_step.remove(&PlanStep::AssessQuality);
    }

    // 3. Default promptless/general image -> DescribeVisual
    if best_per_step.is_empty() && effective_has_image {
        best_per_step.insert(
            PlanStep::DescribeVisual,
            (0.85, "default_visual_breakdown".to_string()),
        );
    }

    // 4. Sort deterministically into canonical pipeline execution order
    let mut scored: Vec<StepScore> = best_per_step
        .into_iter()
        .map(|(step, (score, matched_clause))| StepScore {
            step,
            score: (score * 1000.0).round() / 1000.0,
            matched_clause,
        })
        .collect();
    scored.sort_by_key(|s| s.step.execution_order());

    let steps: Vec<PlanStep> = scored.iter().map(|s| s.step).collect();
    let restoration_mode = if steps.contains(&PlanStep::RestorePhoto) {
        Some(infer_restoration_mode(&low))
    } else {
        None
    };
    let requires_biometric_consent = steps.iter().any(|s| s.is_biometric());
    let reasoning = if steps.is_empty() {
        "No high-confidence intent matched -> escalate or redirect".to_string()
    } else {
        steps
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" -> ")
    };

    ExecutionPlan {
        task_id,
        stage: PlannerStage::HybridPrototype,
        steps,
        step_scores: scored,
        restoration_mode,
        requires_biometric_consent,
        reasoning,
    }
}

// ─── Stage 2: Optional Structured JSON Planner via Ollama ───────────────────

/// Reads `ARKIB_SEMANTIC_PLANNER=true|1|yes` (default `false` so tests stay fast and offline-safe).
pub fn semantic_planner_enabled() -> bool {
    std::env::var("ARKIB_SEMANTIC_PLANNER")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Parses and validates a structured JSON planner response from Ollama:
/// `{"steps": ["restore_photo", "check_authenticity", "translate_ms_my"], "reasoning": "..."}`.
/// Rejects unknown step names and strips image-only steps when `has_image == false`.
pub fn parse_ollama_planner_json(raw: &str, has_image: bool) -> Option<(Vec<PlanStep>, String)> {
    let trimmed = raw.trim();
    let json_slice = if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}'))
        && start < end
    {
        &trimmed[start..=end]
    } else {
        trimmed
    };
    let parsed: Value = serde_json::from_str(json_slice).ok()?;
    let arr = parsed.get("steps")?.as_array()?;
    let mut seen = HashSet::new();
    let mut steps = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str()
            && let Some(step) = PlanStep::from_wire_str(s)
            && (has_image || !step.requires_image())
            && seen.insert(step)
        {
            steps.push(step);
        }
    }
    if steps.is_empty() {
        return None;
    }
    steps.sort_by_key(|s| s.execution_order());
    let reasoning = parsed
        .get("reasoning")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Ollama structured semantic planner")
        .to_string();
    Some((steps, reasoning))
}

async fn query_ollama_semantic_planner(
    http: &reqwest::Client,
    cfg: &AppConfig,
    prompt_only: &str,
    has_image: bool,
) -> Option<(Vec<PlanStep>, String)> {
    let model = std::env::var("ARKIB_PLANNER_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "qwen2.5:3b".to_string());
    let sys = r#"You are the ArkibVision multi-intent task planner.
Return STRICT JSON only: {"steps": [...], "reasoning": "short summary"}.
Allowed step values ONLY:
- "identify_face"
- "describe_visual"
- "ocr_document"
- "htr_manuscript"
- "restore_photo"
- "check_authenticity"
- "assess_quality"
- "translate_ms_my"
- "translate_en"
- "search_archive"
- "analyze_document"
Select every step needed for the user's request in execution order."#;

    let user_msg = format!(
        "has_image={has_image}\nuser_prompt={}",
        prompt_only.chars().take(600).collect::<String>()
    );
    let body = json!({
        "model": model,
        "stream": false,
        "format": "json",
        "messages": [
            { "role": "system", "content": sys },
            { "role": "user", "content": user_msg }
        ],
        "options": { "temperature": 0.0, "num_predict": 160 }
    });

    let resp = http
        .post(&cfg.ollama_url)
        .timeout(Duration::from_secs(6))
        .json(&body)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let payload: Value = resp.json().await.ok()?;
    let content = payload
        .pointer("/message/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    parse_ollama_planner_json(content, has_image)
}

/// Two-stage hybrid semantic planner:
/// - Always runs Stage 1 (`plan_hybrid_local`) first (<1ms, offline-safe).
/// - When `ARKIB_SEMANTIC_PLANNER=true` and Stage 1 is empty or low-confidence (< 0.75),
///   queries Stage 2 Ollama structured JSON planner with deterministic fallback.
pub async fn plan_hybrid(
    http: &reqwest::Client,
    cfg: &AppConfig,
    user_text: &str,
    has_image: bool,
    file_inspection: Option<&FileInspection>,
) -> ExecutionPlan {
    let mut local = plan_hybrid_local(user_text, has_image, file_inspection);
    if !semantic_planner_enabled() {
        return local;
    }

    let (prompt_only, _) = split_prompt_and_attached_doc(user_text);
    if prompt_only.trim().is_empty() {
        return local;
    }
    let min_score = local
        .step_scores
        .iter()
        .map(|s| s.score)
        .fold(f64::INFINITY, f64::min);
    let should_consult_llm = local.steps.is_empty() || min_score < 0.75;
    if !should_consult_llm {
        return local;
    }

    let effective_has_image =
        has_image || file_inspection.is_some_and(|fi| fi.kind.is_image());
    if let Some((llm_steps, llm_reason)) =
        query_ollama_semantic_planner(http, cfg, &prompt_only, effective_has_image).await
    {
        let low = prompt_only.to_ascii_lowercase();
        local.stage = PlannerStage::SemanticOllama;
        local.step_scores = llm_steps
            .iter()
            .map(|&step| StepScore {
                step,
                score: 0.90,
                matched_clause: "ollama_semantic_json".to_string(),
            })
            .collect();
        local.restoration_mode = if llm_steps.contains(&PlanStep::RestorePhoto) {
            Some(infer_restoration_mode(&low))
        } else {
            None
        };
        local.requires_biometric_consent = llm_steps.iter().any(|s| s.is_biometric());
        local.steps = llm_steps;
        local.reasoning = llm_reason;
    } else if !local.steps.is_empty() {
        local.stage = PlannerStage::DeterministicFallback;
    }

    local
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn build_minimal_zip_with_entry(entry_name: &str, content: &[u8]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file(entry_name, opts).unwrap();
            zw.write_all(content).unwrap();
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn test_magic_byte_and_mime_inspection_docx_pdf_xlsx_images_csv() {
        // 1. PDF magic bytes override misleading .csv extension!
        let pdf_bytes = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n";
        let insp_pdf = inspect_file_magic_and_mime(pdf_bytes, Some("tricky.csv"), Some("text/csv"));
        assert_eq!(insp_pdf.kind, DetectedFileKind::Pdf);
        assert_eq!(insp_pdf.detection_method, "magic_bytes");
        assert!(insp_pdf.kind.is_prose_document());
        assert!(!insp_pdf.kind.is_spreadsheet());

        // 2. DOCX (OOXML ZIP with word/document.xml) containing commas is NEVER misclassified as CSV
        let docx_bytes = build_minimal_zip_with_entry(
            "word/document.xml",
            b"<w:document><w:body><w:p>a, b, c, d, e</w:p></w:body></w:document>",
        );
        let insp_docx = inspect_file_magic_and_mime(&docx_bytes, Some("report.bin"), None);
        assert_eq!(insp_docx.kind, DetectedFileKind::Docx);
        assert_eq!(insp_docx.detection_method, "magic_zip_ooxml");
        assert!(insp_docx.kind.is_prose_document());

        // 3. XLSX (OOXML ZIP with xl/workbook.xml)
        let xlsx_bytes = build_minimal_zip_with_entry("xl/workbook.xml", b"<workbook/>");
        let insp_xlsx = inspect_file_magic_and_mime(&xlsx_bytes, Some("sheet.bin"), None);
        assert_eq!(insp_xlsx.kind, DetectedFileKind::Xlsx);
        assert!(insp_xlsx.kind.is_spreadsheet());

        // 4. PNG / JPEG / WEBP magic bytes
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        assert_eq!(
            inspect_file_magic_and_mime(png, None, None).kind,
            DetectedFileKind::ImagePng
        );
        let jpg = b"\xFF\xD8\xFF\xE0\x00\x10JFIF";
        assert_eq!(
            inspect_file_magic_and_mime(jpg, None, None).kind,
            DetectedFileKind::ImageJpeg
        );
        let webp = b"RIFF\x24\x00\x00\x00WEBPVP8 ";
        assert_eq!(
            inspect_file_magic_and_mime(webp, None, None).kind,
            DetectedFileKind::ImageWebp
        );

        // 5. Real CSV via MIME/extension
        let csv = b"Date,Event,Location\n1957-08-31,Merdeka,Stadium Merdeka\n";
        let insp_csv = inspect_file_magic_and_mime(csv, Some("events.csv"), Some("text/csv"));
        assert_eq!(insp_csv.kind, DetectedFileKind::Csv);
        assert!(insp_csv.kind.is_spreadsheet());
    }

    #[test]
    fn test_multi_intent_prompt_restore_auth_translate_ms_my() {
        let prompt = "Restore this photo, check if it is AI-generated, and translate the caption to Bahasa Malaysia";
        let plan = plan_hybrid_local(prompt, true, None);
        assert_eq!(
            plan.steps,
            vec![
                PlanStep::RestorePhoto,
                PlanStep::CheckAuthenticity,
                PlanStep::TranslateMsMy,
            ],
            "Expected [RestorePhoto, CheckAuthenticity, TranslateMsMy], got {:?}",
            plan.steps
        );
        assert!(!plan.requires_biometric_consent);
        assert_eq!(plan.target_queue_lane(), QueueLane::Gpu);
    }

    #[test]
    fn test_multi_intent_jawi_manuscript_chain() {
        let prompt = "Clean this faded Jawi manuscript, read it, translate to English, and check authenticity";
        let plan = plan_hybrid_local(prompt, true, None);
        assert_eq!(
            plan.steps,
            vec![
                PlanStep::RestorePhoto,
                PlanStep::HtrManuscript,
                PlanStep::CheckAuthenticity,
                PlanStep::TranslateEn,
            ]
        );
        assert_eq!(plan.restoration_mode.as_deref(), Some("jawi_manuscript"));
    }

    #[test]
    fn test_fail_closed_guest_consent_on_multi_step_biometric_plan() {
        let prompt = "Identify who is in this photo and restore it";
        let plan = plan_hybrid_local(prompt, true, None);
        assert!(plan.contains_biometric());
        assert!(plan.steps.contains(&PlanStep::IdentifyFace));
        assert!(plan.steps.contains(&PlanStep::RestorePhoto));

        // Create a temporary dummy file for SHA-256 binding
        let tmp = std::env::temp_dir().join(format!("arkib_consent_test_{}.jpg", unix_now()));
        std::fs::write(&tmp, b"\xFF\xD8\xFF\xE0fake_jpeg_payload").unwrap();
        let tmp_str = tmp.to_string_lossy().to_string();

        // 1. Unconsented guest -> MUST fail closed and return signed ConsentChallenge
        let guest_no_token = GuestRequestContext::guest(true, "v1", "gsess_test1", false);
        let challenge = enforce_plan_guest_consent(&plan, &guest_no_token, Some(&tmp_str), true)
            .expect_err("Unconsented guest with multi-step IdentifyFace MUST halt");
        assert!(!challenge.token.is_empty());
        assert_eq!(challenge.ttl_secs, GUEST_CONSENT_TOKEN_TTL_SECS);
        assert_eq!(challenge.consent_version, "v1");

        // 2. Guest presenting valid server-signed token for THIS image -> allowed!
        let guest_valid = GuestRequestContext::guest(true, "v1", "gsess_test1", false)
            .with_consent_token(Some(challenge.token.clone()));
        assert!(
            enforce_plan_guest_consent(&plan, &guest_valid, Some(&tmp_str), true).is_ok(),
            "Valid HMAC consent token must pass multi-step consent gate"
        );

        // 3. Guest presenting tampered token -> MUST fail closed!
        let guest_tampered = GuestRequestContext::guest(true, "v1", "gsess_test1", false)
            .with_consent_token(Some(format!("{}x", challenge.token)));
        assert!(
            enforce_plan_guest_consent(&plan, &guest_tampered, Some(&tmp_str), true).is_err(),
            "Tampered token must fail closed"
        );

        // 4. Staff bypasses guest consent challenge
        let staff = GuestRequestContext::staff();
        assert!(enforce_plan_guest_consent(&plan, &staff, Some(&tmp_str), true).is_ok());

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_parse_ollama_semantic_planner_json_validation() {
        let raw = r#"{"steps": ["restore_photo", "unknown_hack", "check_authenticity", "translate_ms_my"], "reasoning": "multi-step"}"#;
        let (steps, reason) = parse_ollama_planner_json(raw, true).expect("valid JSON");
        assert_eq!(
            steps,
            vec![
                PlanStep::RestorePhoto,
                PlanStep::CheckAuthenticity,
                PlanStep::TranslateMsMy
            ]
        );
        assert_eq!(reason, "multi-step");

        // When has_image = false, image-only steps must be stripped safely
        let (text_steps, _) = parse_ollama_planner_json(raw, false).expect("text step remains");
        assert_eq!(text_steps, vec![PlanStep::TranslateMsMy]);
    }
}
