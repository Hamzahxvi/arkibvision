#![forbid(unsafe_code)]

//! Redis Streams Async Job Queue (`src/queue/redis_queue.rs`)
//!
//! Activated when `ARKIB_REDIS_URL` is configured. Routes workloads onto two explicit Redis
//! Stream lanes (`arkib:jobs:cpu` and `arkib:jobs:gpu`) with consumer groups (`arkib-workers`)
//! and TTL-backed job status hashes (`arkib:job:{job_id}`) so CPU/GPU worker pools scale
//! independently without model thrashing.

use crate::queue::{
    CONSUMER_GROUP, ClaimedJob, JobPayload, JobRecord, JobStatus, QueueLane, STREAM_CPU, STREAM_GPU,
};
use chrono::Utc;
use redis::aio::ConnectionManager;
use redis::streams::{StreamReadOptions, StreamReadReply};
use serde_json::Value;

const JOB_RECORD_TTL_SECS: u64 = 24 * 60 * 60;

#[derive(Clone)]
pub struct RedisQueue {
    conn: ConnectionManager,
}

impl RedisQueue {
    pub async fn connect(redis_url: &str) -> Result<Self, String> {
        let client = redis::Client::open(redis_url)
            .map_err(|e| format!("Invalid ARKIB_REDIS_URL: {e}"))?;
        let conn = ConnectionManager::new(client)
            .await
            .map_err(|e| format!("Failed connecting to Redis: {e}"))?;
        let queue = Self { conn };
        queue.ensure_consumer_group(STREAM_CPU).await?;
        queue.ensure_consumer_group(STREAM_GPU).await?;
        Ok(queue)
    }

    async fn ensure_consumer_group(&self, stream: &str) -> Result<(), String> {
        let mut conn = self.conn.clone();
        let res: redis::RedisResult<String> = redis::cmd("XGROUP")
            .arg("CREATE")
            .arg(stream)
            .arg(CONSUMER_GROUP)
            .arg("0")
            .arg("MKSTREAM")
            .query_async(&mut conn)
            .await;
        match res {
            Ok(_) => Ok(()),
            Err(err) if err.to_string().contains("BUSYGROUP") => Ok(()),
            Err(err) => Err(format!(
                "Failed ensuring Redis consumer group on {stream}: {err}"
            )),
        }
    }

    fn job_key(job_id: &str) -> String {
        format!("arkib:job:{job_id}")
    }

    pub async fn ping(&self) -> bool {
        let mut conn = self.conn.clone();
        let res: redis::RedisResult<String> = redis::cmd("PING").query_async(&mut conn).await;
        res.map(|s| s.eq_ignore_ascii_case("PONG")).unwrap_or(false)
    }

    pub async fn enqueue(&self, payload: JobPayload) -> Result<JobRecord, String> {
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
        let rec_json = serde_json::to_string(&rec)
            .map_err(|e| format!("Failed serializing JobRecord: {e}"))?;
        let payload_json = serde_json::to_string(&payload)
            .map_err(|e| format!("Failed serializing JobPayload: {e}"))?;

        let mut conn = self.conn.clone();
        let _: () = redis::cmd("SETEX")
            .arg(Self::job_key(&rec.job_id))
            .arg(JOB_RECORD_TTL_SECS)
            .arg(&rec_json)
            .query_async(&mut conn)
            .await
            .map_err(|e| format!("Redis SETEX failed for job {}: {e}", rec.job_id))?;

        let stream = payload.lane.stream_name();
        let _: String = redis::cmd("XADD")
            .arg(stream)
            .arg("*")
            .arg("job_id")
            .arg(&payload.job_id)
            .arg("payload")
            .arg(&payload_json)
            .query_async(&mut conn)
            .await
            .map_err(|e| format!("Redis XADD failed on {stream}: {e}"))?;

        Ok(rec)
    }

    pub async fn get_job(&self, job_id: &str) -> Result<Option<JobRecord>, String> {
        let mut conn = self.conn.clone();
        let raw: Option<String> = redis::cmd("GET")
            .arg(Self::job_key(job_id))
            .query_async(&mut conn)
            .await
            .map_err(|e| format!("Redis GET failed for job {job_id}: {e}"))?;
        match raw {
            Some(s) => serde_json::from_str::<JobRecord>(&s)
                .map(Some)
                .map_err(|e| format!("Corrupt JobRecord JSON for {job_id}: {e}")),
            None => Ok(None),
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
        let mut rec = match self.get_job(job_id).await? {
            Some(existing) => existing,
            None => JobRecord {
                job_id: job_id.to_string(),
                lane: QueueLane::Cpu,
                status,
                progress,
                result: None,
                error: None,
                created_at: Utc::now().to_rfc3339(),
                updated_at: Utc::now().to_rfc3339(),
            },
        };
        rec.status = status;
        rec.progress = progress.min(100);
        if result.is_some() {
            rec.result = result;
        }
        if error.is_some() {
            rec.error = error;
        }
        rec.updated_at = Utc::now().to_rfc3339();

        let rec_json = serde_json::to_string(&rec)
            .map_err(|e| format!("Failed serializing updated JobRecord: {e}"))?;
        let mut conn = self.conn.clone();
        let _: () = redis::cmd("SETEX")
            .arg(Self::job_key(job_id))
            .arg(JOB_RECORD_TTL_SECS)
            .arg(&rec_json)
            .query_async(&mut conn)
            .await
            .map_err(|e| format!("Redis SETEX update failed for {job_id}: {e}"))?;
        Ok(())
    }

    pub async fn claim_next(
        &self,
        lane: QueueLane,
        consumer_name: &str,
        block_ms: u64,
    ) -> Result<Option<ClaimedJob>, String> {
        let stream = lane.stream_name();
        let opts = StreamReadOptions::default()
            .group(CONSUMER_GROUP, consumer_name)
            .count(1)
            .block(block_ms as usize);
        let mut conn = self.conn.clone();
        let reply: Option<StreamReadReply> = redis::AsyncCommands::xread_options(
            &mut conn,
            &[stream],
            &[">"],
            &opts,
        )
        .await
        .map_err(|e| format!("Redis XREADGROUP failed on {stream}: {e}"))?;

        let Some(reply) = reply else {
            return Ok(None);
        };
        for key in reply.keys {
            for id in key.ids {
                let entry_id = id.id.clone();
                let payload_str: Option<String> = id.get("payload");
                if let Some(raw) = payload_str {
                    let payload = serde_json::from_str::<JobPayload>(&raw)
                        .map_err(|e| format!("Invalid JobPayload in stream {stream}: {e}"))?;
                    return Ok(Some(ClaimedJob { entry_id, payload }));
                }
            }
        }
        Ok(None)
    }

    pub async fn ack(&self, lane: QueueLane, entry_id: &str) -> Result<(), String> {
        let stream = lane.stream_name();
        let mut conn = self.conn.clone();
        let _: i64 = redis::cmd("XACK")
            .arg(stream)
            .arg(CONSUMER_GROUP)
            .arg(entry_id)
            .query_async(&mut conn)
            .await
            .map_err(|e| format!("Redis XACK failed on {stream}/{entry_id}: {e}"))?;
        Ok(())
    }
}
