#![forbid(unsafe_code)]

//! Phase 3 Dual-Mode Async Job Queue & Split CPU/GPU Worker Pools (`src/queue/mod.rs`)
//!
//! - When `ARKIB_REDIS_URL` is unset or empty, defaults transparently to `LocalQueue`
//!   (zero external dependencies; offline/demo mode and all unit tests pass out of the box).
//! - When `ARKIB_REDIS_URL` is set, uses Redis Streams (`arkib:jobs:cpu` & `arkib:jobs:gpu`)
//!   with consumer groups so CPU-bound workloads (YuNet, PaddleOCR, PyMuPDF, ImageMagick,
//!   Kraken HTR, forensics, conservation) and GPU-bound workloads (`qwen3-vl:4b`,
//!   `TranslateGemma`, photo restoration/upscaling) scale independently without model thrashing.

pub mod local_queue;
pub mod redis_queue;

use crate::orchestrator::GuestRequestContext;
use crate::planner::PlanStep;
use crate::service::ArkibService;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::watch;

pub use local_queue::LocalQueue;
pub use redis_queue::RedisQueue;

pub const STREAM_CPU: &str = "arkib:jobs:cpu";
pub const STREAM_GPU: &str = "arkib:jobs:gpu";
pub const CONSUMER_GROUP: &str = "arkib-workers";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueLane {
    Cpu,
    Gpu,
}

impl QueueLane {
    pub fn stream_name(self) -> &'static str {
        match self {
            Self::Cpu => STREAM_CPU,
            Self::Gpu => STREAM_GPU,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerMode {
    Combined,
    Cpu,
    Gpu,
    All,
}

impl WorkerMode {
    /// Parses `--worker cpu|gpu|all` or `--worker=cpu|gpu|all` from CLI args.
    /// Returns `Ok(WorkerMode::Combined)` when `--worker` is omitted.
    pub fn parse_from_args(args: &[String]) -> Result<Self, String> {
        let mut iter = args.iter().skip(1);
        while let Some(arg) = iter.next() {
            if arg == "--worker" {
                let val = iter
                    .next()
                    .ok_or_else(|| "Missing value for --worker (expected cpu|gpu|all)".to_string())?;
                return Self::from_str_val(val);
            }
            if let Some(val) = arg.strip_prefix("--worker=") {
                return Self::from_str_val(val);
            }
        }
        Ok(Self::Combined)
    }

    pub fn from_str_val(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cpu" => Ok(Self::Cpu),
            "gpu" => Ok(Self::Gpu),
            "all" => Ok(Self::All),
            other => Err(format!(
                "Invalid --worker mode '{other}' (expected cpu, gpu, or all)"
            )),
        }
    }

    pub fn lanes(self) -> Vec<QueueLane> {
        match self {
            Self::Cpu => vec![QueueLane::Cpu],
            Self::Gpu => vec![QueueLane::Gpu],
            Self::All | Self::Combined => vec![QueueLane::Cpu, QueueLane::Gpu],
        }
    }

    pub fn is_standalone_worker(self) -> bool {
        matches!(self, Self::Cpu | Self::Gpu | Self::All)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobPayload {
    pub job_id: String,
    pub lane: QueueLane,
    pub prompt: String,
    pub image_path: Option<String>,
    pub plan_steps: Vec<String>,
    pub role: String,
    pub consent_token: Option<String>,
    pub consent_version: String,
    pub session_id_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub job_id: String,
    pub lane: QueueLane,
    pub status: JobStatus,
    pub progress: u8,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct ClaimedJob {
    pub entry_id: String,
    pub payload: JobPayload,
}

/// Determines the target worker queue lane (`cpu` vs `gpu`) for a sequence of plan steps.
/// Any plan requiring `qwen3-vl:4b`, `TranslateGemma`, or photo restoration/upscaling routes
/// to `arkib:jobs:gpu`; pure CPU pipelines (YuNet, PaddleOCR, PyMuPDF, ImageMagick, Kraken HTR,
/// forensics, conservation, search) stay on `arkib:jobs:cpu`.
pub fn lane_for_plan_steps(steps: &[PlanStep]) -> QueueLane {
    if steps.iter().any(|s| s.queue_lane() == QueueLane::Gpu) {
        QueueLane::Gpu
    } else {
        QueueLane::Cpu
    }
}

#[derive(Clone)]
pub enum JobQueueBackend {
    Local(LocalQueue),
    Redis(RedisQueue),
}

impl JobQueueBackend {
    pub fn local_fallback() -> Self {
        Self::Local(LocalQueue::new())
    }

    pub async fn from_env() -> Result<Self, String> {
        let url = std::env::var("ARKIB_REDIS_URL").ok();
        Self::from_redis_url(url.as_deref()).await
    }

    pub async fn from_redis_url(redis_url: Option<&str>) -> Result<Self, String> {
        match redis_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(url) => {
                let rq = RedisQueue::connect(url).await?;
                Ok(Self::Redis(rq))
            }
            None => Ok(Self::Local(LocalQueue::new())),
        }
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Redis(_) => "redis_streams",
            Self::Local(_) => "local_in_process",
        }
    }

    pub async fn redis_connected(&self) -> bool {
        match self {
            Self::Redis(rq) => rq.ping().await,
            Self::Local(_) => false,
        }
    }

    pub async fn enqueue(&self, payload: JobPayload) -> Result<JobRecord, String> {
        match self {
            Self::Redis(rq) => rq.enqueue(payload).await,
            Self::Local(lq) => lq.enqueue(payload),
        }
    }

    pub async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        match self {
            Self::Redis(rq) => rq.get_job(job_id).await,
            Self::Local(lq) => lq.get_job(job_id),
        }
    }

    pub async fn update_job(
        &self,
        job_id: &str,
        status: JobStatus,
        progress: u8,
        result: Option<Value>,
        error: Option<String>,
    ) -> Result<(), String> {
        match self {
            Self::Redis(rq) => rq.update_job(job_id, status, progress, result, error).await,
            Self::Local(lq) => lq.update_job(job_id, status, progress, result, error),
        }
    }

    pub async fn claim_next(
        &self,
        lane: QueueLane,
        consumer_name: &str,
        block_ms: u64,
    ) -> Result<Option<ClaimedJob>, String> {
        match self {
            Self::Redis(rq) => rq.claim_next(lane, consumer_name, block_ms).await,
            Self::Local(lq) => lq.claim_next(lane, block_ms).await,
        }
    }

    pub async fn ack(&self, lane: QueueLane, entry_id: &str) -> Result<(), String> {
        match self {
            Self::Redis(rq) => rq.ack(lane, entry_id).await,
            Self::Local(_) => Ok(()),
        }
    }
}

/// Executes a single claimed job through the structured Phase 3 orchestrator and persists
/// status/progress/result back to the active queue backend (`LocalQueue` or `RedisQueue`).
pub async fn process_claimed_job(
    service: &Arc<ArkibService>,
    queue: &Arc<JobQueueBackend>,
    claimed: ClaimedJob,
) {
    let job_id = claimed.payload.job_id.clone();
    let lane = claimed.payload.lane;
    let _ = queue
        .update_job(&job_id, JobStatus::Running, 15, None, None)
        .await;

    let ctx = if claimed.payload.role.eq_ignore_ascii_case("staff") {
        GuestRequestContext::staff()
    } else {
        let mut g = GuestRequestContext::guest(
            claimed.payload.consent_token.is_some(),
            claimed.payload.consent_version.clone(),
            claimed.payload.session_id_hash.clone(),
            false,
        );
        g.consent_token = claimed.payload.consent_token.clone();
        g
    };

    let outcome = crate::orchestrator::run_orchestrator_turn_structured(
        service,
        &claimed.payload.prompt,
        claimed.payload.image_path.clone(),
        ctx,
        None,
    )
    .await;

    let result_json = json!({
        "reply_markdown": outcome.reply_markdown,
        "lang": outcome.lang,
        "plan_steps": outcome.plan_steps,
        "ui_envelope": outcome.ui_envelope,
        "consent_challenge": outcome.consent_challenge,
        "job_id": job_id,
    });

    if let Err(err) = queue
        .update_job(&job_id, JobStatus::Completed, 100, Some(result_json), None)
        .await
    {
        eprintln!("[ArkibVision][worker] Failed updating job {job_id}: {err}");
    }
    let _ = queue.ack(lane, &claimed.entry_id).await;
}

/// Long-running worker pool loop consuming one or more assigned lanes (`cpu`, `gpu`, or both)
/// until `shutdown` signals `true`.
pub async fn run_worker_loop(
    service: Arc<ArkibService>,
    queue: Arc<JobQueueBackend>,
    lanes: Vec<QueueLane>,
    consumer_name: String,
    mut shutdown: watch::Receiver<bool>,
) {
    let block_ms = if lanes.len() > 1 { 250 } else { 1000 };
    loop {
        if *shutdown.borrow() {
            break;
        }
        let mut handled_any = false;
        for &lane in &lanes {
            if *shutdown.borrow() {
                break;
            }
            match queue.claim_next(lane, &consumer_name, block_ms).await {
                Ok(Some(claimed)) => {
                    handled_any = true;
                    process_claimed_job(&service, &queue, claimed).await;
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!(
                        "[ArkibVision][worker:{consumer_name}] lane={} error: {err}",
                        lane.stream_name()
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
            }
        }
        if !handled_any {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_worker_mode_cli_parsing() {
        let no_flag = vec!["arkib-server".to_string()];
        assert_eq!(WorkerMode::parse_from_args(&no_flag).unwrap(), WorkerMode::Combined);

        let cpu = vec!["arkib-server".to_string(), "--worker".to_string(), "cpu".to_string()];
        assert_eq!(WorkerMode::parse_from_args(&cpu).unwrap(), WorkerMode::Cpu);
        assert_eq!(WorkerMode::Cpu.lanes(), vec![QueueLane::Cpu]);

        let gpu = vec!["arkib-server".to_string(), "--worker=gpu".to_string()];
        assert_eq!(WorkerMode::parse_from_args(&gpu).unwrap(), WorkerMode::Gpu);
        assert_eq!(WorkerMode::Gpu.lanes(), vec![QueueLane::Gpu]);

        let all = vec!["arkib-server".to_string(), "--worker".to_string(), "all".to_string()];
        assert_eq!(WorkerMode::parse_from_args(&all).unwrap(), WorkerMode::All);
        assert_eq!(WorkerMode::All.lanes(), vec![QueueLane::Cpu, QueueLane::Gpu]);

        let bad = vec!["arkib-server".to_string(), "--worker".to_string(), "tpu".to_string()];
        assert!(WorkerMode::parse_from_args(&bad).is_err());
    }

    #[test]
    fn test_lane_splitting_prevents_cpu_gpu_model_thrashing() {
        assert_eq!(QueueLane::Cpu.stream_name(), "arkib:jobs:cpu");
        assert_eq!(QueueLane::Gpu.stream_name(), "arkib:jobs:gpu");

        // CPU workloads
        assert_eq!(
            lane_for_plan_steps(&[PlanStep::IdentifyFace, PlanStep::CheckAuthenticity]),
            QueueLane::Cpu
        );
        assert_eq!(
            lane_for_plan_steps(&[PlanStep::HtrManuscript, PlanStep::OcrDocument, PlanStep::AssessQuality]),
            QueueLane::Cpu
        );

        // GPU workloads
        assert_eq!(lane_for_plan_steps(&[PlanStep::DescribeVisual]), QueueLane::Gpu);
        assert_eq!(lane_for_plan_steps(&[PlanStep::TranslateMsMy]), QueueLane::Gpu);
        assert_eq!(
            lane_for_plan_steps(&[PlanStep::RestorePhoto, PlanStep::CheckAuthenticity]),
            QueueLane::Gpu
        );
    }

    #[tokio::test]
    async fn test_local_queue_enqueue_claim_and_status_transitions() {
        let q = JobQueueBackend::from_redis_url(None)
            .await
            .expect("empty ARKIB_REDIS_URL falls back to LocalQueue");
        assert_eq!(q.backend_name(), "local_in_process");
        assert!(!q.redis_connected().await);

        let payload = JobPayload {
            job_id: "job_test_001".to_string(),
            lane: QueueLane::Cpu,
            prompt: "Verify integrity".to_string(),
            image_path: None,
            plan_steps: vec!["check_authenticity".to_string()],
            role: "guest".to_string(),
            consent_token: None,
            consent_version: "none".to_string(),
            session_id_hash: "gsess_q1".to_string(),
        };

        let queued = q.enqueue(payload).await.expect("enqueue cpu job");
        assert_eq!(queued.status, JobStatus::Queued);
        assert_eq!(queued.lane, QueueLane::Cpu);
        assert_eq!(queued.progress, 0);

        // GPU lane must be empty while CPU lane holds the job
        assert!(q.claim_next(QueueLane::Gpu, "gpu-1", 10).await.unwrap().is_none());

        let claimed = q
            .claim_next(QueueLane::Cpu, "cpu-1", 50)
            .await
            .unwrap()
            .expect("must claim CPU job");
        assert_eq!(claimed.payload.job_id, "job_test_001");

        q.update_job(
            "job_test_001",
            JobStatus::Completed,
            100,
            Some(json!({ "reply_markdown": "ok" })),
            None,
        )
        .await
        .unwrap();
        q.ack(QueueLane::Cpu, &claimed.entry_id).await.unwrap();

        let done = q.get_job("job_test_001").await.unwrap().expect("job exists");
        assert_eq!(done.status, JobStatus::Completed);
        assert_eq!(done.progress, 100);
        assert_eq!(done.result.unwrap()["reply_markdown"], "ok");
    }
}
