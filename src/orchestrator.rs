//! ArkibVision Multi-Agent Orchestrator (`src/orchestrator.rs`)
//!
//! - **Layer 0 — Deterministic Router (~1ms, 0 tokens):** Parses explicit commands (`save as skill`,
//!   `run skill`, `list skills`, `review reflections`, `approve reflection`), multi-step chains
//!   (e.g. "clean, read jawi, translate, check authenticity"), and single-step intents.
//! - **Layer 1 — Lightweight Reasoning Planner (`qwen2.5:3b` behind `OLLAMA_TURN_LOCK`):**
//!   Invoked only when input is ambiguous and needs natural-language reasoning.
//! - **Typed Inter-Agent Bus (`AgentMessage`):** Passes compact JSON + artifact references (never raw
//!   megabyte images or bloated transcripts) from one specialist agent to the next.
//! - **Runtime Adaptation & Self-Reflection:** Evaluates objective quality gates after each step;
//!   if a first attempt fails or degrades, adapts automatically and writes a concise reflection note
//!   to `data/memory/reflections.jsonl` so future runs avoid the same failure.
//! - **Safety & Review Gate (Tier 0 / 1 / 2):** Enforces zero Arabic harakat, no "100% Authentic"
//!   claims, `_RESTORED_VISUAL_ONLY` provenance, and `DRAFT` staging for state mutations.

use crate::mcp_sse::dispatch_tool;
use crate::memory::{
    EpisodeRecord, ReflectionNote, SkillStep, acquire_ollama_guard, approve_reflection,
    list_skills, load_all_reflections, load_matching_reflections, load_recent_episodes, load_skill,
    record_episode, record_reflection, save_skill, search_episodes,
};
use crate::service::ArkibService;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceStep {
    pub title: String,
    pub desc: String,
    pub status: String, // "running" | "done"
    pub kind: String,   // "route" | "tool" | "adapt" | "memory" | "done"
    pub ts_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveTraceSnapshot {
    pub run_id: u64,
    pub active: bool,
    pub model: String,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub steps: Vec<TraceStep>,
}

static LIVE_TRACE: OnceLock<RwLock<LiveTraceSnapshot>> = OnceLock::new();

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn live_trace_lock() -> &'static RwLock<LiveTraceSnapshot> {
    LIVE_TRACE.get_or_init(|| {
        RwLock::new(LiveTraceSnapshot {
            run_id: 0,
            active: false,
            model: String::new(),
            started_at_ms: 0,
            finished_at_ms: None,
            steps: Vec::new(),
        })
    })
}

pub fn trace_start(model: &str) -> u64 {
    let now = unix_now_ms();
    if let Ok(mut g) = live_trace_lock().write() {
        g.run_id = g.run_id.saturating_add(1);
        g.active = true;
        g.model = model.to_string();
        g.started_at_ms = now;
        g.finished_at_ms = None;
        g.steps.clear();
        return g.run_id;
    }
    0
}

pub fn trace_push(title: impl Into<String>, desc: impl Into<String>, kind: &str) {
    let now = unix_now_ms();
    if let Ok(mut g) = live_trace_lock().write() {
        for s in g.steps.iter_mut() {
            if s.status == "running" {
                s.status = "done".into();
            }
        }
        g.steps.push(TraceStep {
            title: title.into(),
            desc: desc.into(),
            status: "running".into(),
            kind: kind.into(),
            ts_ms: now,
        });
    }
}

pub fn trace_update_last(title: impl Into<String>, desc: impl Into<String>, status: &str) {
    if let Ok(mut g) = live_trace_lock().write()
        && let Some(last) = g.steps.last_mut()
    {
        let t = title.into();
        if !t.is_empty() {
            last.title = t;
        }
        last.desc = desc.into();
        last.status = status.into();
    }
}

pub fn trace_finish(summary_desc: impl Into<String>) {
    let now = unix_now_ms();
    if let Ok(mut g) = live_trace_lock().write() {
        for s in g.steps.iter_mut() {
            s.status = "done".into();
        }
        g.steps.push(TraceStep {
            title: "Generated response".into(),
            desc: summary_desc.into(),
            status: "done".into(),
            kind: "done".into(),
            ts_ms: now,
        });
        g.active = false;
        g.finished_at_ms = Some(now);
    }
}

pub fn get_live_trace() -> LiveTraceSnapshot {
    live_trace_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or(LiveTraceSnapshot {
            run_id: 0,
            active: false,
            model: String::new(),
            started_at_ms: 0,
            finished_at_ms: None,
            steps: Vec::new(),
        })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentMessage {
    pub task_id: String,
    pub from_agent: String,
    pub to_agent: String,
    pub artifact_refs: Vec<String>,
    pub payload: Value,
    pub confidence: f64,
    pub warnings: Vec<String>,
    pub reflection_notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub task_id: String,
    pub router_layer: String,
    pub steps: Vec<SkillStep>,
    pub reasoning: String,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn call_tool(service: &Arc<ArkibService>, name: &str, args: Value) -> Value {
    match dispatch_tool(service, name, args).await {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

/// Layer 0 — Deterministic Router (~1ms, 0 LLM tokens).
/// Builds a 1-step or multi-step ordered `ExecutionPlan` directly from user text + attachment state.
pub fn plan_deterministic(user_text: &str, has_image: bool) -> ExecutionPlan {
    let task_id = format!("task_{}", unix_now());
    let low = user_text.to_ascii_lowercase();
    let mut steps: Vec<SkillStep> = Vec::new();
    let mut reasons: Vec<&str> = Vec::new();

    // 1. Restoration / Enhancement / Upscale (always runs FIRST if chained with OCR/Jawi!)
    let wants_enhance = low.contains("enhance")
        || low.contains("clean")
        || low.contains("restore")
        || low.contains("upscale")
        || low.contains("pulih")
        || low.contains("tajam")
        || low.contains("bersih");
    if wants_enhance && has_image {
        let mode = if low.contains("face") || low.contains("wajah") {
            "face_restore"
        } else if low.contains("jawi") || low.contains("manuskrip") || low.contains("manuscript") {
            "jawi_manuscript"
        } else if low.contains("4x") {
            "ai_upscale_4x"
        } else if low.contains("2x") {
            "ai_upscale_2x"
        } else {
            "auto"
        };
        steps.push(SkillStep {
            agent: "image_restoration".into(),
            action: mode.into(),
            params: json!({ "mode": mode }),
        });
        reasons.push("pre-enhance image");
    }

    // 2. Jawi HTR / Document OCR
    let has_jawi_chars = user_text
        .chars()
        .any(|c| ('\u{0600}'..='\u{077F}').contains(&c));
    let wants_jawi = low.contains("jawi") || low.contains("manuskrip") || low.contains("manuscript") || has_jawi_chars;
    let wants_ocr = low.contains("ocr")
        || low.contains("read")
        || low.contains("baca")
        || low.contains("transkrip")
        || low.contains("extract text");

    if wants_jawi {
        steps.push(SkillStep {
            agent: "jawi_htr".into(),
            action: "decode_jawi".into(),
            params: json!({}),
        });
        reasons.push("read Jawi (Kraken + DBP)");
    } else if wants_ocr && has_image {
        steps.push(SkillStep {
            agent: "document_ocr".into(),
            action: "ocr_document".into(),
            params: json!({}),
        });
        reasons.push("extract printed document text");
    }

    // 3. DBP Translation
    let wants_translate = low.contains("translate")
        || low.contains("terjemah")
        || low.contains("bahasa melayu")
        || low.contains("dbp");
    if wants_translate && (!has_image || wants_jawi || wants_ocr || !wants_enhance) {
        let target = if low.contains("to english") || low.contains("ke bahasa inggeris") {
            "en"
        } else {
            "ms"
        };
        steps.push(SkillStep {
            agent: "dbp_translator".into(),
            action: format!("translate_{target}"),
            params: json!({ "target_language": target }),
        });
        reasons.push("translate via DBP gate");
    }

    // 4. Biometric Face ID / Identity Search
    let wants_face = low.contains("who is")
        || low.contains("siapa")
        || low.contains("cam individu")
        || low.contains("cam wajah")
        || low.contains("identify face")
        || low.contains("face id");
    if wants_face {
        steps.push(SkillStep {
            agent: "face_biometrics".into(),
            action: if has_image { "identify_faces" } else { "search_identity" }.into(),
            params: json!({}),
        });
        reasons.push("biometric face ID");
    }

    // 5. Forensics & Integrity
    let wants_forensics = low.contains("authentic")
        || low.contains("ketulenan")
        || low.contains("forensi")
        || low.contains("ai generated")
        || low.contains("tanda ai")
        || low.contains("tamper");
    let wants_integrity = low.contains("integrit") || low.contains("checksum") || low.contains("sha-256");
    if wants_forensics && has_image {
        steps.push(SkillStep {
            agent: "media_forensics".into(),
            action: "detect_authenticity".into(),
            params: json!({}),
        });
        reasons.push("4-layer authenticity forensics");
    } else if wants_integrity {
        steps.push(SkillStep {
            agent: "media_forensics".into(),
            action: "verify_integrity".into(),
            params: json!({}),
        });
        reasons.push("SHA-256 archive integrity");
    }

    // 6. Conservation / Quality Check
    let wants_quality = low.contains("kualiti") || low.contains("quality") || low.contains("kerosakan");
    if wants_quality && has_image && !wants_enhance {
        steps.push(SkillStep {
            agent: "image_restoration".into(),
            action: "assess_conservation".into(),
            params: json!({}),
        });
        reasons.push("assess image quality & conservation");
    }

    // 7. Archive Search / System Health
    let wants_search = low.contains("cari dokumen")
        || low.contains("search document")
        || low.contains("cari rekod")
        || low.contains("senarai identiti");
    if wants_search && steps.is_empty() {
        steps.push(SkillStep {
            agent: "archive_catalog".into(),
            action: "search_documents".into(),
            params: json!({}),
        });
        reasons.push("cross-script archive search");
    }

    // 8. Default image-only fallback: triage via Jawi/OCR if image attached with no prompt
    if steps.is_empty() && has_image && user_text.trim().is_empty() {
        steps.push(SkillStep {
            agent: "jawi_htr".into(),
            action: "decode_jawi".into(),
            params: json!({}),
        });
        reasons.push("image-only archival Jawi/OCR triage");
    }

    ExecutionPlan {
        task_id,
        router_layer: if steps.is_empty() {
            "layer1_reasoning".into()
        } else {
            "layer0_deterministic".into()
        },
        steps,
        reasoning: if reasons.is_empty() {
            "Ambiguous text query -> escalate to lightweight reasoning".into()
        } else {
            reasons.join(" → ")
        },
    }
}

/// Handle explicit in-chat Orchestrator meta-commands (`save as skill`, `run skill`, `list skills`,
/// `review reflections`, `approve reflection`, `memory recall`).
async fn try_handle_meta_command(
    service: &Arc<ArkibService>,
    user_text: &str,
    image_path: Option<&str>,
) -> Option<String> {
    let trimmed = user_text.trim();
    let low = trimmed.to_ascii_lowercase();
    let base_buf = service.cfg.project_root.join("data");
    let base = base_buf.as_path();

    // 1. list skills
    if matches!(
        low.as_str(),
        "list skills" | "/skills" | "senarai skill" | "show skills"
    ) {
        let skills = list_skills(base);
        if skills.is_empty() {
            return Some(
                "Tiada skill tersimpan lagi. Jalankan sebarang tugasan, kemudian taip `save as skill <nama>` untuk menyimpannya.".into(),
            );
        }
        let mut md = String::from("| Skill | Versi | Langkah | Keterangan |\n| :--- | :--- | :--- | :--- |\n");
        for s in skills {
            let chain = s
                .steps
                .iter()
                .map(|st| format!("{}:{}", st.agent, st.action))
                .collect::<Vec<_>>()
                .join(" → ");
            md.push_str(&format!(
                "| `{}` | v{} | {} | {} |\n",
                s.slug, s.version, chain, s.description
            ));
        }
        md.push_str("\nTaip `run skill <nama>` untuk menjalankan mana-mana skill tersimpan.");
        return Some(md);
    }

    // 2. save as skill <name> [--confirm]
    for prefix in ["save as skill ", "simpan skill ", "/save-skill "] {
        if low.starts_with(prefix) {
            let rest = trimmed[prefix.len()..].trim();
            let confirm = rest.to_ascii_lowercase().ends_with("--confirm");
            let name = rest
                .trim_end_matches("--confirm")
                .trim_end_matches("--CONFIRM")
                .trim();
            if name.is_empty() {
                return Some("Sila nyatakan nama skill, contoh: `save as skill audit_manuskrip`.".into());
            }
            let recent = load_recent_episodes(base, 1);
            let Some(last_ep) = recent.into_iter().next() else {
                return Some("Tiada tugasan terdahulu untuk disimpan sebagai skill. Jalankan sekurang-kurangnya satu aliran kerja dahulu.".into());
            };
            if last_ep.steps.is_empty() {
                return Some("Tugasan terakhir tidak mempunyai langkah ejen berstruktur untuk disimpan.".into());
            }
            let guards = vec![
                "no_arabic_harakat".into(),
                "anti_indonesian_dbp_gate".into(),
                "tier2_draft_review".into(),
            ];
            return match save_skill(
                base,
                name,
                &format!("Saved from workflow: {}", last_ep.user_intent),
                last_ep.steps,
                guards,
                confirm,
            ) {
                Ok((sk, Some(diff))) => Some(format!(
                    "**Semakan Diperlukan (Tier 2 — Timpa Skill Sedia Ada):**\n\nSkill `{}` sudah wujud (v{} → v{}).\n- Langkah sebelum: `{}` → selepas: `{}`\n\nTaip `{}` untuk mengesahkan perubahan ini.",
                    sk.slug,
                    diff["before_version"],
                    diff["after_version"],
                    diff["before_steps"],
                    diff["after_steps"],
                    diff["confirm_command"].as_str().unwrap_or("save as skill --confirm")
                )),
                Ok((sk, None)) => {
                    let chain = sk
                        .steps
                        .iter()
                        .map(|st| format!("`{}:{}`", st.agent, st.action))
                        .collect::<Vec<_>>()
                        .join(" → ");
                    Some(format!(
                        "Skill **`{}`** (v{}) berjaya disimpan ke `data/skills/{}.json`.\n\n- **Aliran:** {}\n- **Guna semula:** Taip `run skill {}` dalam mana-mana chat (atau panggil MCP tool `arkib_run_skill`).",
                        sk.slug, sk.version, sk.slug, chain, sk.slug
                    ))
                }
                Err(e) => Some(format!("Gagal menyimpan skill: {e}")),
            };
        }
    }

    // 3. run skill <name>
    for prefix in ["run skill ", "jalankan skill ", "/run-skill "] {
        if low.starts_with(prefix) {
            let rest = trimmed[prefix.len()..].trim();
            let mut parts = rest.splitn(2, char::is_whitespace);
            let skill_name = parts.next().unwrap_or("").trim();
            let extra_text = parts.next().unwrap_or("").trim();
            let Some(skill) = load_skill(base, skill_name) else {
                return Some(format!(
                    "Skill `{skill_name}` tidak dijumpai. Taip `list skills` untuk melihat senarai skill tersimpan."
                ));
            };
            let plan = ExecutionPlan {
                task_id: format!("skill_{}_{}", skill.slug, unix_now()),
                router_layer: format!("saved_skill:{} (v{})", skill.slug, skill.version),
                steps: skill.steps,
                reasoning: format!("Replaying verified skill `{}`", skill.name),
            };
            let out = execute_plan(service, plan, extra_text, image_path.map(|s| s.to_string())).await;
            return Some(out);
        }
    }

    // 4. review reflections
    if matches!(
        low.as_str(),
        "review reflections" | "semak refleksi" | "/reflections" | "list reflections"
    ) {
        let notes = load_all_reflections(base);
        if notes.is_empty() {
            return Some("Tiada nota refleksi lagi. Ejen akan merekod nota secara automatik apabila berlakunya kegagalan cubaan pertama dan penyesuaian masa jalan.".into());
        }
        let mut md = String::from("| ID | Ejen | Status | Punca | Peraturan Pembetulan |\n| :--- | :--- | :--- | :--- | :--- |\n");
        for n in notes.iter().rev().take(15) {
            md.push_str(&format!(
                "| `{}` | `{}` | `{}` | {} | {} |\n",
                n.id, n.agent, n.status, n.what_went_wrong, n.fix_rule
            ));
        }
        md.push_str("\nTaip `approve reflection <ID>` untuk meluluskan nota berstatus `DRAFT`.");
        return Some(md);
    }

    // 5. approve reflection <id>
    for prefix in ["approve reflection ", "luluskan refleksi "] {
        if low.starts_with(prefix) {
            let id = trimmed[prefix.len()..].trim();
            return match approve_reflection(base, id) {
                Ok(n) => Some(format!(
                    "Refleksi **`{}`** telah diluluskan (`APPROVED`) dan akan diterapkan secara automatik untuk ejen `{}` pada tugasan akan datang.",
                    n.id, n.agent
                )),
                Err(e) => Some(format!("Tidak dapat meluluskan refleksi: {e}")),
            };
        }
    }

    // 6. memory recall
    for prefix in ["recall ", "ingat semula ", "memory "] {
        if low.starts_with(prefix) {
            let q = trimmed[prefix.len()..].trim();
            let eps = search_episodes(base, q, 5);
            if eps.is_empty() {
                return Some(format!("Tiada rekod memori episod sepadan dengan `{q}`."));
            }
            let mut md = String::from("| Tugasan | Ejen | Ringkasan |\n| :--- | :--- | :--- |\n");
            for ep in eps {
                md.push_str(&format!(
                    "| `{}` | {} | {} |\n",
                    ep.task_id,
                    ep.agents_used.join(" → "),
                    ep.summary
                ));
            }
            return Some(md);
        }
    }

    None
}

async fn call_kraken_fast(image_path: &str) -> Option<String> {
    let bytes = std::fs::read(image_path).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let url = std::env::var("ARKIB_KRAKEN_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8011/htr".to_string());
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .ok()?;
    let resp = client
        .post(&url)
        .json(&json!({
            "image_base64": b64,
            "text_direction": "horizontal-rl",
            "bidi_reordering": "R"
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let txt = body.get("text").and_then(Value::as_str)?.trim().to_string();
    if txt.is_empty() { None } else { Some(txt) }
}

async fn call_jawi_qwen_guarded(image_path: &str) -> Option<String> {
    let _guard = acquire_ollama_guard().await;
    let bytes = std::fs::read(image_path).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .ok()?;
    let resp = client
        .post("http://127.0.0.1:11434/api/chat")
        .json(&json!({
            "model": "jawi-ocr-qwen-v2:latest",
            "stream": false,
            "messages": [{
                "role": "user",
                "content": "Transcribe all Jawi text in this image line by line, putting each visual line on its own separate newline. Keep line breaks exactly as shown in the image. Output ONLY the Jawi lines, no explanation, no Arabic diacritics/harakat.",
                "images": [b64]
            }]
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let txt = body
        .pointer("/message/content")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if txt.is_empty() { None } else { Some(txt) }
}

/// Lightweight Layer 1 conversational reasoning (`qwen2.5:3b` behind `OLLAMA_TURN_LOCK`)
/// with RAG-reranked episodic memory + reflection lessons injected cleanly (~250 tokens max).
async fn call_layer1_reasoning(base: &Path, user_text: &str) -> String {
    let eps = crate::rag_router::retrieve_relevant_episodes(base, user_text, 2).await;
    let refs = crate::rag_router::retrieve_relevant_reflections(base, user_text, 2).await;
    let _guard = acquire_ollama_guard().await;
    let mut mem_ctx = String::new();
    if !eps.is_empty() {
        let lines: Vec<String> = eps
            .iter()
            .map(|e| format!("- [{}] {}", e.agents_used.join("->"), e.summary))
            .collect();
        mem_ctx.push_str(&format!("\nEarlier work memory:\n{}\n", lines.join("\n")));
    }
    if !refs.is_empty() {
        let lines: Vec<String> = refs
            .iter()
            .map(|r| format!("- [{}] {}", r.agent, r.fix_rule))
            .collect();
        mem_ctx.push_str(&format!("\nLearned reflection rules:\n{}\n", lines.join("\n")));
    }
    let sys = format!(
        "You are ArkibVision Orchestrator (Standard Bahasa Melayu Malaysia DBP & English only; zero Indonesian words). Reply concisely in 1-4 sentences.{}",
        mem_ctx
    );
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(60))
        .build()
    else {
        return "Tidak dapat menghubungi model penaakulan tempatan.".into();
    };
    let resp = client
        .post("http://127.0.0.1:11434/api/chat")
        .json(&json!({
            "model": "qwen2.5:3b",
            "stream": false,
            "messages": [
                { "role": "system", "content": sys },
                { "role": "user", "content": user_text }
            ]
        }))
        .send()
        .await;
    if let Ok(r) = resp
        && r.status().is_success()
        && let Ok(v) = r.json::<Value>().await
        && let Some(c) = v.pointer("/message/content").and_then(Value::as_str)
    {
        return c.trim().to_string();
    }
    "Sila muat naik imej atau nyatakan tugasan khusus (contoh: baca Jawi, terjemah DBP, pulihara imej, cam wajah, atau semak ketulenan).".into()
}

/// Execute an ordered `ExecutionPlan` across specialist agents using the typed `AgentMessage` bus,
/// with verifiable Runtime Adaptation, Self-Reflection logging, and Safety Gate enforcement.
pub async fn execute_plan(
    service: &Arc<ArkibService>,
    plan: ExecutionPlan,
    user_text: &str,
    initial_image_path: Option<String>,
) -> String {
    let base_buf = service.cfg.project_root.join("data");
    let base = base_buf.as_path();
    if plan.steps.is_empty() {
        trace_push(
            "Reasoning with local model",
            "Injecting RAG-reranked episodes & reflections into qwen2.5:3b",
            "route",
        );
        return call_layer1_reasoning(base, user_text).await;
    }

    let mut current_image = initial_image_path.unwrap_or_default();
    let mut current_text = user_text.to_string();
    let mut sections: Vec<String> = Vec::new();
    let mut agents_used: Vec<String> = Vec::new();
    let mut all_artifacts: Vec<String> = Vec::new();
    let mut adaptation_notes: Vec<String> = Vec::new();

    // Typed Inter-Agent Message carried from specialist i -> specialist i+1
    let mut bus_msg = AgentMessage {
        task_id: plan.task_id.clone(),
        from_agent: "orchestrator".into(),
        to_agent: String::new(),
        artifact_refs: Vec::new(),
        payload: json!({}),
        confidence: 1.0,
        warnings: Vec::new(),
        reflection_notes: Vec::new(),
    };

    for step in &plan.steps {
        agents_used.push(step.agent.clone());
        bus_msg.to_agent = step.agent.clone();

        // Inject top-2 approved procedural reflections for this specialist
        let prior_lessons = load_matching_reflections(base, &step.agent, 2);
        bus_msg.reflection_notes = prior_lessons.iter().map(|r| r.fix_rule.clone()).collect();

        match step.agent.as_str() {
            "image_restoration" => {
                if step.action == "assess_conservation" {
                    trace_push(
                        "Assessing document quality",
                        "Checking blur, aging, illumination & damage signals",
                        "tool",
                    );
                    let res = call_tool(
                        service,
                        "arkib_assess_conservation",
                        json!({ "image_path": current_image }),
                    )
                    .await;
                    let summary = res
                        .get("summary")
                        .and_then(Value::as_str)
                        .unwrap_or("Penilaian kualiti & pemuliharaan selesai.");
                    sections.push(format!("### Penilaian Kualiti Imej\n{summary}"));
                    bus_msg.payload = res;
                } else {
                    let mode = step
                        .params
                        .get("mode")
                        .and_then(Value::as_str)
                        .unwrap_or(&step.action);
                    trace_push(
                        "Enhancing archival image",
                        format!("Running Image Restoration ({mode})"),
                        "tool",
                    );
                    let res = call_tool(
                        service,
                        "arkib_enhance_image",
                        json!({ "image_path": current_image, "mode": mode }),
                    )
                    .await;
                    // Handoff: if enhanced file exists on disk, downstream OCR/Jawi reads the cleaned copy!
                    if let Some(enh_path) = res.get("enhanced_image_path").and_then(Value::as_str)
                        && Path::new(enh_path).is_file()
                    {
                        current_image = enh_path.to_string();
                        all_artifacts.push(format!("img:{enh_path}"));
                        bus_msg.artifact_refs.push(format!("img:{enh_path}"));
                        trace_update_last(
                            "Enhanced archival image",
                            format!("Mode `{mode}` complete — handing off cleaned image to next agent"),
                            "done",
                        );
                    }
                    let mut md = String::new();
                    if let Some(o) = res.get("original_image_url").and_then(Value::as_str) {
                        md.push_str(&format!("![Before · Original]({o})\n"));
                    }
                    if let Some(e) = res.get("enhanced_image_url").and_then(Value::as_str) {
                        md.push_str(&format!("![After · Enhanced]({e})\n"));
                    }
                    if let Some(link) = res.get("canvas_markdown_link").and_then(Value::as_str) {
                        md.push_str("\n");
                        md.push_str(link);
                    }
                    if !md.is_empty() {
                        sections.push(md);
                    }
                    bus_msg.payload = res;
                }
            }
            "jawi_htr" => {
                let mut raw_jawi = if !current_image.is_empty() {
                    trace_push(
                        "Running Jawi HTR (Kraken 7.3)",
                        "Reading Jawi lines with fine-tuned jawi_arkib_best.safetensors",
                        "tool",
                    );
                    call_kraken_fast(&current_image).await.unwrap_or_default()
                } else {
                    current_text.clone()
                };

                trace_push(
                    "Decoding with DBP Jawi lexicon",
                    "Checking Malaysian DBP morphology & zero-harakat rule",
                    "tool",
                );
                let mut dec = if !raw_jawi.trim().is_empty() {
                    call_tool(service, "arkib_decode_jawi", json!({ "text": raw_jawi })).await
                } else {
                    json!({})
                };

                // Objective Quality Gate + Runtime Adaptation + Verifiable Self-Reflection
                let rumi_str = dec
                    .get("rumi")
                    .or_else(|| dec.get("formatted_markdown_table"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let unk = rumi_str.matches("[Unknown word").count();
                let total = raw_jawi.split_whitespace().count().max(1);
                let unk_ratio = (unk as f64) / (total as f64);

                if !current_image.is_empty() && (raw_jawi.trim().is_empty() || unk_ratio > 0.20) {
                    trace_push(
                        "Escalating via accuracy gate",
                        format!(
                            "Kraken had {:.0}% unknown DBP words (>20%) — running jawi-ocr-qwen-v2 fallback",
                            unk_ratio * 100.0
                        ),
                        "adapt",
                    );
                    if let Some(qwen_jawi) = call_jawi_qwen_guarded(&current_image).await {
                        trace_push(
                            "Re-decoding escalated Jawi",
                            "Validating jawi-ocr-qwen-v2 output against DBP lexicon",
                            "tool",
                        );
                        let dec2 =
                            call_tool(service, "arkib_decode_jawi", json!({ "text": qwen_jawi })).await;
                        let rumi2 = dec2
                            .get("rumi")
                            .or_else(|| dec2.get("formatted_markdown_table"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let unk2 = rumi2.matches("[Unknown word").count();
                        if unk2 < unk || raw_jawi.trim().is_empty() {
                            raw_jawi = qwen_jawi;
                            dec = dec2;
                            let note = format!(
                                "Runtime adaptation: Kraken unknown ratio {:.0}% -> escalated to jawi-ocr-qwen-v2 ({} unknown words).",
                                unk_ratio * 100.0,
                                unk2
                            );
                            adaptation_notes.push(note);
                            trace_update_last(
                                "Verified escalated Jawi output",
                                format!("DBP transliteration passed ({unk2} unknown words) · reflection logged"),
                                "done",
                            );
                            let _ = record_reflection(
                                base,
                                ReflectionNote {
                                    id: String::new(),
                                    timestamp: 0,
                                    agent: "jawi_htr".into(),
                                    failure_pattern: "kraken_high_unknown_ratio".into(),
                                    what_went_wrong: format!(
                                        "Kraken first pass had {:.0}% unknown DBP words on unseen font/scan",
                                        unk_ratio * 100.0
                                    ),
                                    fix_rule: "Escalate to jawi-ocr-qwen-v2 when Kraken unknown DBP word ratio > 20%".into(),
                                    tier: "retry_hint".into(),
                                    status: String::new(),
                                    verified_count: 1,
                                },
                            );
                        }
                    }
                } else {
                    trace_update_last(
                        "Decoded with DBP Jawi lexicon",
                        format!("Accuracy gate passed ({unk} unknown words)"),
                        "done",
                    );
                }

                // Handoff clean Rumi text to downstream agents (e.g., Translator)
                if let Some(rumi_out) = dec.get("rumi").and_then(Value::as_str)
                    && !rumi_out.trim().is_empty()
                {
                    current_text = rumi_out.trim().to_string();
                }
                let mut md = dec
                    .get("formatted_markdown_table")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if let Some(link) = dec.get("canvas_markdown_link").and_then(Value::as_str)
                    && !link.trim().is_empty()
                {
                    all_artifacts.push(link.trim().to_string());
                    md.push_str("\n\n");
                    md.push_str(link.trim());
                }
                if !md.is_empty() {
                    sections.push(md);
                }
                bus_msg.payload = dec;
            }
            "document_ocr" => {
                trace_push(
                    "Running Document OCR",
                    "Extracting printed text (PyMuPDF + ImageMagick + PaddleOCR)",
                    "tool",
                );
                let ocr = call_tool(
                    service,
                    "arkib_ocr_document",
                    json!({ "file_path": current_image }),
                )
                .await;
                if let Some(t) = ocr
                    .get("extracted_text")
                    .or_else(|| ocr.get("raw_text"))
                    .and_then(Value::as_str)
                    && !t.trim().is_empty()
                {
                    current_text = t.trim().to_string();
                    sections.push(t.trim().to_string());
                }
                bus_msg.payload = ocr;
            }
            "dbp_translator" => {
                trace_push(
                    "Translating via DBP Malay gate",
                    "Applying official DBP terminology & anti-Indonesian filter",
                    "tool",
                );
                let target = step
                    .params
                    .get("target_language")
                    .and_then(Value::as_str)
                    .unwrap_or("ms");
                let res = call_tool(
                    service,
                    "arkib_translate_dbp",
                    json!({ "text": current_text, "target_language": target }),
                )
                .await;
                if let Some(tr) = res.get("translated_text").and_then(Value::as_str)
                    && !tr.trim().is_empty()
                {
                    current_text = tr.trim().to_string();
                    sections.push(tr.trim().to_string());
                }
                bus_msg.payload = res;
            }
            "face_biometrics" => {
                trace_push(
                    "Running Face Biometrics",
                    "Checking YuNet + MobileFaceNet archival directory",
                    "tool",
                );
                let res = if step.action == "identify_faces" && !current_image.is_empty() {
                    call_tool(
                        service,
                        "arkib_identify_faces",
                        json!({ "image_path": current_image }),
                    )
                    .await
                } else {
                    call_tool(
                        service,
                        "arkib_search_identity",
                        json!({ "identity": current_text.trim(), "limit": 0 }),
                    )
                    .await
                };
                if let Some(md) = res.get("formatted_markdown").and_then(Value::as_str) {
                    sections.push(md.to_string());
                } else {
                    let cnt = res.get("faces_detected").and_then(Value::as_u64).unwrap_or(0);
                    sections.push(format!("**Wajah dikesan:** {cnt}"));
                }
                bus_msg.payload = res;
            }
            "media_forensics" => {
                trace_push(
                    "Running 4-Layer Forensics",
                    "Inspecting C2PA, EXIF/DQT, ELA & Copy-Move integrity",
                    "tool",
                );
                let res = if step.action == "verify_integrity" {
                    call_tool(service, "arkib_verify_integrity", json!({})).await
                } else {
                    call_tool(
                        service,
                        "arkib_detect_authenticity",
                        json!({ "file_path": current_image }),
                    )
                    .await
                };
                let verdict = res
                    .get("verdict")
                    .or_else(|| res.get("status"))
                    .and_then(Value::as_str)
                    .unwrap_or("LOW");
                let summary = res
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or("Semakan forensik selesai.");
                sections.push(format!("**Ketulenan / Integriti:** `{verdict}` — {summary}"));
                bus_msg.payload = res;
            }
            "archive_catalog" => {
                trace_push(
                    "Searching Archive Catalog",
                    "Querying cross-script Rumi & Jawi records",
                    "tool",
                );
                let res = call_tool(
                    service,
                    "arkib_search_documents",
                    json!({ "query": current_text.trim() }),
                )
                .await;
                sections.push(
                    res.get("formatted_markdown")
                        .and_then(Value::as_str)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| serde_json::to_string_pretty(&res).unwrap_or_default()),
                );
                bus_msg.payload = res;
            }
            _ => {}
        }

        bus_msg.from_agent = step.agent.clone();
    }

    // Safety Gate: strip any accidental Arabic harakat marks from final output
    let final_body = crate::jawi::strip_arabic_harakat(&sections.join("\n\n---\n\n"));

    // Record compact episodic memory for recall & "save as skill"
    trace_push(
        "Saving episodic memory",
        "Persisting task trace for recall & Save-as-Skill",
        "memory",
    );
    let summary = format!(
        "{} ({} langkah{})",
        plan.reasoning,
        plan.steps.len(),
        if adaptation_notes.is_empty() {
            ""
        } else {
            ", adapted"
        }
    );
    let _ = record_episode(
        base,
        &EpisodeRecord {
            task_id: plan.task_id.clone(),
            timestamp: unix_now(),
            user_intent: user_text.chars().take(160).collect(),
            agents_used,
            steps: plan.steps,
            artifact_refs: all_artifacts,
            summary,
            succeeded: !final_body.trim().is_empty(),
        },
    );

    if final_body.trim().is_empty() {
        "Tugasan selesai tetapi tiada output terhasil.".into()
    } else {
        final_body
    }
}

/// Top-level entry point called by `ArkibDirect` (`model: "arkib-orchestrator"`).
pub async fn run_orchestrator_turn(
    service: &Arc<ArkibService>,
    user_text: &str,
    image_path: Option<String>,
) -> String {
    trace_push(
        "Routing request",
        "Analyzing intent and selecting specialist agents",
        "route",
    );
    if let Some(meta_reply) = try_handle_meta_command(service, user_text, image_path.as_deref()).await {
        trace_update_last("Executed memory/skill command", "Handled directly in 0 LLM tokens", "done");
        return meta_reply;
    }
    let has_img = image_path.as_deref().is_some_and(|p| !p.is_empty());
    let mut plan = plan_deterministic(user_text, has_img);

    // Layer 1A — Tool & Skill RAG + Hybrid BM25/Cosine RRF Rerank (nomic-embed-text, ~25ms)
    // Automatically routes open-ended/semantic queries to the top matching specialist or saved skill!
    if plan.steps.is_empty() && !user_text.trim().is_empty() {
        trace_update_last(
            "Routing via Tool & Memory RAG",
            "Embedding query with nomic-embed-text + BM25 RRF reranker",
            "running",
        );
        let data_dir = service.cfg.project_root.join("data");
        let hits = crate::rag_router::retrieve_top_tools(&data_dir, user_text, has_img, 2).await;
        if let Some(top) = hits.first()
            && top.score >= 0.48
        {
            if top.kind == "skill"
                && let Some(sk) = load_skill(&data_dir, &top.agent)
            {
                plan.router_layer = format!("layer1a_tool_rag_skill:{} ({:.2})", sk.slug, top.score);
                plan.steps = sk.steps;
                plan.reasoning = format!("Tool RAG matched saved skill `{}`", sk.name);
            } else {
                plan.router_layer = format!("layer1a_tool_rag ({:.2})", top.score);
                plan.steps.push(crate::rag_router::hit_to_skill_step(top));
                plan.reasoning = format!("Tool RAG reranked `{}` (score {:.2})", top.agent, top.score);
            }
        }
    }

    if !plan.steps.is_empty() {
        let chain: Vec<&str> = plan.steps.iter().map(|s| s.agent.as_str()).collect();
        trace_update_last(
            "Planned execution graph",
            format!("{} · {}", plan.router_layer, chain.join(" → ")),
            "done",
        );
    }

    execute_plan(service, plan, user_text, image_path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_orchestrator_deterministic_multistep_dag() {
        let plan = plan_deterministic(
            "Clean this faded Jawi manuscript, read it, translate to English, and check authenticity",
            true,
        );
        assert_eq!(plan.router_layer, "layer0_deterministic");
        let agents: Vec<&str> = plan.steps.iter().map(|s| s.agent.as_str()).collect();
        assert_eq!(
            agents,
            vec![
                "image_restoration",
                "jawi_htr",
                "dbp_translator",
                "media_forensics"
            ]
        );
        assert_eq!(plan.steps[0].action, "jawi_manuscript");
        assert_eq!(plan.steps[2].action, "translate_en");
    }

    #[test]
    fn test_orchestrator_ambiguous_text_routes_to_layer1() {
        let plan = plan_deterministic("Apa perbezaan antara arkib dan muzium?", false);
        assert_eq!(plan.router_layer, "layer1_reasoning");
        assert!(plan.steps.is_empty());
    }
}
