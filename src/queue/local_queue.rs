#![forbid(unsafe_code)]

//! In-Process Local Async Job Queue (`src/queue/local_queue.rs`)
//!
//! Default backend when `ARKIB_REDIS_URL` is unset or empty so offline/demo mode and all
//! existing unit tests run with zero external infrastructure dependencies.

use crate::queue::{ClaimedJob, JobPayload, JobRecord, JobStatus, QueueLane};
use chrono::Utc;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::Notify;

const MAX_RETAINED_JOBS: usize = 512;

#[derive(Clone)]
pub struct LocalQueue {
    cpu_queue: Arc<Mutex<VecDeque<JobPayload>>>,
    gpu_queue: Arc<Mutex<VecDeque<JobPayload>>>,
    cpu_notify: Arc<Notify>,
    gpu_notify: Arc<Notify>,
    jobs: Arc<RwLock<HashMap<String, JobRecord>>>,
    job_order: Arc<Mutex<VecDeque<String>>>,
}

impl Default for LocalQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalQueue {
    pub fn new() -> Self {
        Self {
            cpu_queue: Arc::new(Mutex::new(VecDeque::new())),
            gpu_queue: Arc::new(Mutex::new(VecDeque::new())),
            cpu_notify: Arc::new(Notify::new()),
            gpu_notify: Arc::new(Notify::new()),
            jobs: Arc::new(RwLock::new(HashMap::new())),
            job_order: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    pub fn enqueue(&self, payload: JobPayload) -> Result<JobRecord, String> {
        let now = Utc::now().to_rfc3339();
        let rec = JobRecord {
            job_id: payload.job_id.clone(),
            lane: payload.lane,
            status: JobStatus::Queued,
            progress: 0,
            result: None,
            error: None,
            created_at: now.clone(),
            updated_at: now,
        };

        {
            let mut map = self
                .jobs
                .write()
                .map_err(|_| "local queue jobs lock poisoned".to_string())?;
            map.insert(rec.job_id.clone(), rec.clone());
            let mut order = self
                .job_order
                .lock()
                .map_err(|_| "local queue order lock poisoned".to_string())?;
            order.push_back(rec.job_id.clone());
            while order.len() > MAX_RETAINED_JOBS {
                if let Some(old_id) = order.pop_front() {
                    map.remove(&old_id);
                }
            }
        }

        match payload.lane {
            QueueLane::Cpu => {
                self.cpu_queue
                    .lock()
                    .map_err(|_| "local cpu queue lock poisoned".to_string())?
                    .push_back(payload);
                self.cpu_notify.notify_one();
            }
            QueueLane::Gpu => {
                self.gpu_queue
                    .lock()
                    .map_err(|_| "local gpu queue lock poisoned".to_string())?
                    .push_back(payload);
                self.gpu_notify.notify_one();
            }
        }

        Ok(rec)
    }

    pub fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        let map = self
            .jobs
            .read()
            .map_err(|_| "local queue jobs lock poisoned".to_string())?;
        Ok(map.get(job_id).cloned())
    }

    pub fn update_job(
        &self,
        job_id: &str,
        status: JobStatus,
        progress: u8,
        result: Option<Value>,
        error: Option<String>,
    ) -> Result<(), String> {
        let mut map = self
            .jobs
            .write()
            .map_err(|_| "local queue jobs lock poisoned".to_string())?;
        if let Some(rec) = map.get_mut(job_id) {
            rec.status = status;
            rec.progress = progress.min(100);
            if result.is_some() {
                rec.result = result;
            }
            if error.is_some() {
                rec.error = error;
            }
            rec.updated_at = Utc::now().to_rfc3339();
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn queue_depth(&self, lane: QueueLane) -> usize {
        let q = match lane {
            QueueLane::Cpu => &self.cpu_queue,
            QueueLane::Gpu => &self.gpu_queue,
        };
        q.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub async fn claim_next(
        &self,
        lane: QueueLane,
        block_ms: u64,
    ) -> Result<Option<ClaimedJob>, String> {
        let (queue, notify) = match lane {
            QueueLane::Cpu => (&self.cpu_queue, &self.cpu_notify),
            QueueLane::Gpu => (&self.gpu_queue, &self.gpu_notify),
        };

        if let Some(payload) = queue
            .lock()
            .map_err(|_| "local queue lock poisoned".to_string())?
            .pop_front()
        {
            return Ok(Some(ClaimedJob {
                entry_id: format!("local-{}", payload.job_id),
                payload,
            }));
        }

        if block_ms == 0 {
            return Ok(None);
        }

        let _ = tokio::time::timeout(Duration::from_millis(block_ms), notify.notified()).await;

        let payload_opt = queue
            .lock()
            .map_err(|_| "local queue lock poisoned".to_string())?
            .pop_front();
        Ok(payload_opt.map(|payload| ClaimedJob {
            entry_id: format!("local-{}", payload.job_id),
            payload,
        }))
    }
}
