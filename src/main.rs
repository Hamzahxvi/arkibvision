#![forbid(unsafe_code)]

mod admin;
mod agent_graph;
mod analytics;
mod archives;
mod audit;
mod biometrics;
mod browser_agent;
mod canvas;
mod categories;
mod compare;
mod config;
mod conservation;
mod direct_chat;
mod export;
mod forensics;
mod idp;
mod jawi;
mod mcp_sse;
mod memory;
mod metadata;
mod monitor;
mod ocr_pipeline;
mod orchestrator;
mod preferences;
mod rag_router;
mod relations;
mod revisions;
mod service;
mod storage;
mod translate;
mod vector_store;
mod vision_ops;

use crate::config::AppConfig;
use crate::service::ArkibService;
use axum::extract::{Request, State};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// RAII guard so cancelled/dropped HTTP requests never leak `in_flight` counts.
struct InFlightGuard {
    service: Arc<ArkibService>,
    started: Instant,
    completed: bool,
}

impl InFlightGuard {
    fn new(service: Arc<ArkibService>) -> Self {
        service.monitor.begin_request();
        Self {
            service,
            started: Instant::now(),
            completed: false,
        }
    }

    fn finish(mut self, is_error: bool) {
        self.completed = true;
        let elapsed_ms = self.started.elapsed().as_millis() as u64;
        self.service.monitor.finish_request(elapsed_ms, is_error);
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.completed {
            let elapsed_ms = self.started.elapsed().as_millis() as u64;
            self.service.monitor.finish_request(elapsed_ms, false);
        }
    }
}

async fn monitor_middleware(
    State(service): State<Arc<ArkibService>>,
    req: Request,
    next: Next,
) -> Response {
    // Skip long-lived SSE connections (all-in-one /sse and scoped /mcp/:scope/sse)
    if req.uri().path().ends_with("/sse") {
        return next.run(req).await;
    }
    let guard = InFlightGuard::new(service);
    let resp = next.run(req).await;
    guard.finish(resp.status().is_server_error());
    resp
}

pub(crate) async fn build_health_payload(service: &ArkibService) -> Value {
    let identities = service.store.list_counts().len();
    let vectors = service.store.total_vectors();
    let locations = archives::list_locations(&service.cfg).len();
    let documents = archives::list_documents(&service.cfg).len();
    let pg_connected = service.storage.pg_connected().await;
    json!({
        "status": "ok",
        "service": "arkib-server",
        "version": env!("CARGO_PKG_VERSION"),
        "runtime": "rust",
        "storage_backend": service.storage.backend_name(),
        "pg_connected": pg_connected,
        "inference_max_concurrent": crate::orchestrator::inference_concurrency_capacity(),
        "inference_in_flight": crate::orchestrator::inference_in_flight(),
        "face_embedding_model": service.engine.face_model_name(),
        "face_embedding_dim": service.engine.face_embedding_dim(),
        "face_model_fallback_active": service.engine.is_face_model_fallback_active(),
        "default_face_threshold": service.engine.default_identify_threshold(),
        "identities": identities,
        "vectors": vectors,
        "locations": locations,
        "documents": documents,
    })
}

async fn health_handler(State(service): State<Arc<ArkibService>>) -> Json<Value> {
    Json(build_health_payload(&service).await)
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    println!("Shutdown signal received; stopping ArkibVision server gracefully...");
}

#[tokio::main]
async fn main() {
    let cfg = AppConfig::load();
    let args: Vec<String> = std::env::args().collect();

    // CLI mode: `--migrate-from-json` idempotently migrates metadata.json, arkib_vectors.json,
    // and guest_face_audit.jsonl into PostgreSQL + pgvector and verifies row counts + audit hash chain.
    if args.iter().any(|a| a == "--migrate-from-json") {
        let cli_url = args
            .windows(2)
            .find(|w| w[0] == "--database-url")
            .map(|w| w[1].clone())
            .or_else(|| std::env::var("ARKIB_DATABASE_URL").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let Some(db_url) = cli_url else {
            eprintln!("Error: ARKIB_DATABASE_URL is not set (or pass --database-url <postgres://...>)");
            std::process::exit(1);
        };

        let pg = match crate::storage::PgStore::connect_and_migrate(&db_url).await {
            Ok(p) => p,
            Err(err) => {
                eprintln!("Migration startup error: {err}");
                std::process::exit(1);
            }
        };

        match pg.migrate_from_json(&cfg).await {
            Ok(summary) => {
                println!("=== ArkibVision Flat-File -> PostgreSQL Migration Summary ===");
                println!(
                    "  archive_entities    : {} upserted ({} total in PostgreSQL)",
                    summary.entities_upserted, summary.entities_total_pg
                );
                println!(
                    "  biometric_vectors   : {} upserted ({} total in PostgreSQL)",
                    summary.vectors_upserted, summary.vectors_total_pg
                );
                println!(
                    "  guest_face_audit_log: {} inserted, {} skipped ({} total in PostgreSQL, {} legacy re-chained)",
                    summary.audit_rows_inserted,
                    summary.audit_rows_skipped,
                    summary.audit_rows_total_pg,
                    summary.legacy_audit_rows_rechained
                );
                println!(
                    "  audit_chain_verified: OK ({} chained entries verified from GENESIS)",
                    summary.audit_chain_verified
                );
                println!(
                    "{}",
                    serde_json::to_string_pretty(&summary).unwrap_or_else(|_| "{}".into())
                );
            }
            Err(err) => {
                eprintln!("Migration error: {err}");
                std::process::exit(1);
            }
        }
        return;
    }

    let storage = match crate::storage::StorageBackend::from_env(&cfg).await {
        Ok(s) => Arc::new(s),
        Err(err) => {
            eprintln!("Fatal storage initialization error: {err}");
            std::process::exit(1);
        }
    };
    if let Some(pg) = storage.as_pg() {
        crate::orchestrator::register_active_pg_audit_store(Arc::new(pg.clone()));
    }

    let service = match ArkibService::new_with_storage(cfg.clone(), storage.clone()) {
        Ok(s) => Arc::new(s),
        Err(err) => {
            eprintln!("Fatal startup error: {err}");
            std::process::exit(1);
        }
    };
    let _overlay_cnt = crate::jawi::reload_jawi_lexicon_overlay(&cfg.project_root.join("data"));
    if std::env::var("ARKIB_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .is_none()
    {
        eprintln!("[WARN][security] ARKIB_API_KEY not set; running in local-dev unauthenticated mode");
    }

    // CLI mode: `--verify-face <image_path>` for instant biometric smoke-testing.
    if args.len() >= 3 && args[1] == "--verify-face" {
        let out = service.tool_identify_faces(
            &args[2],
            service.engine.default_identify_threshold(),
            false,
        );
        println!(
            "{}",
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "{}".into())
        );
        return;
    }

    // CLI mode: `--reindex-faces` rebuilds all enrolled face vectors with the active encoder.
    if args.len() >= 2 && args[1] == "--reindex-faces" {
        match service.reindex_faces_from_originals() {
            Ok(out) => println!(
                "{}",
                serde_json::to_string_pretty(&out).unwrap_or_else(|_| "{}".into())
            ),
            Err(err) => {
                eprintln!("Re-index error: {err}");
                std::process::exit(1);
            }
        }
        return;
    }

    // CLI mode: `--enroll-dir <dir>` for batch enrollment from `<dir>/<Name>/*.jpg`.
    if args.len() >= 3 && args[1] == "--enroll-dir" {
        match service.enroll_directory(&PathBuf::from(&args[2])) {
            Ok(out) => println!(
                "{}",
                serde_json::to_string_pretty(&out).unwrap_or_else(|_| "{}".into())
            ),
            Err(err) => {
                eprintln!("Batch enrollment error: {err}");
                std::process::exit(1);
            }
        }
        return;
    }

    let shared_admin_state = admin::AdminState {
        service: service.clone(),
        sessions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
    };
    admin::register_shared_admin_sessions(shared_admin_state.sessions.clone());
    let admin_routes = match admin::admin_router(shared_admin_state.clone()) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Fatal Admin Portal error: {err}");
            std::process::exit(1);
        }
    };
    let canvas_routes = canvas::canvas_router(shared_admin_state);

    let health_route = Router::new()
        .route("/health", get(health_handler))
        .with_state(service.clone());

    let max_body_mb: usize = std::env::var("ARKIB_MAX_BODY_MB")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(64)
        .clamp(4, 256);

    let app: Router = mcp_sse::mcp_router(service.clone())
        .merge(direct_chat::direct_chat_router(service.clone()))
        .merge(admin_routes)
        .merge(canvas_routes)
        .merge(health_route)
        .layer(axum::extract::DefaultBodyLimit::max(max_body_mb * 1024 * 1024))
        .layer(middleware::from_fn(direct_chat::security_cors_and_auth_middleware))
        .layer(middleware::from_fn_with_state(
            service.clone(),
            monitor_middleware,
        ));

    let addr_str = format!("{}:{}", cfg.host, cfg.port);
    let addr: SocketAddr = addr_str.parse().unwrap_or_else(|_| {
        eprintln!("Invalid ARKIB_HOST:ARKIB_PORT '{addr_str}'");
        std::process::exit(1);
    });

    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("Failed binding {addr}: {err}");
            std::process::exit(1);
        }
    };

    let ident_count = service.store.list_counts().len();
    let vec_count = service.store.total_vectors();
    println!(
        "ArkibVision MCP Server v{} listening on http://{}/sse ({} identities / {} vectors)",
        env!("CARGO_PKG_VERSION"),
        addr,
        ident_count,
        vec_count
    );
    println!(
        "Admin Portal: Integrated inside LibreChat ({}/#arkib-admin) | Health: http://127.0.0.1:{}/health",
        cfg.librechat_url, cfg.port
    );
    println!(
        "Storage Backend: {} | Inference Concurrency Cap: {}",
        service.storage.backend_name(),
        crate::orchestrator::inference_concurrency_capacity()
    );
    println!("Roles Active: Guest (default, staging review) | Admin (valid admin_key required)");

    if let Err(err) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        eprintln!("Server error: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_health_telemetry_fields_and_in_flight_tracking() {
        let cfg = AppConfig::load();
        let service = ArkibService::new(cfg).expect("init ArkibService in json_file mode");

        let before = build_health_payload(&service).await;
        assert_eq!(before["status"].as_str(), Some("ok"));
        assert_eq!(before["storage_backend"].as_str(), Some("json_file"));
        assert_eq!(before["pg_connected"].as_bool(), Some(false));
        assert!(before["face_model_fallback_active"].is_boolean());

        let max_conc = before["inference_max_concurrent"]
            .as_u64()
            .expect("inference_max_concurrent must be integer");
        assert!(max_conc >= 1);
        let base_in_flight = before["inference_in_flight"]
            .as_u64()
            .expect("inference_in_flight must be integer");

        // Acquire an inference permit and verify telemetry reflects +1 in flight.
        let permit = crate::orchestrator::acquire_inference_permit().await;
        let during = build_health_payload(&service).await;
        let during_in_flight = during["inference_in_flight"].as_u64().unwrap();
        assert!(
            during_in_flight >= base_in_flight + 1,
            "Expected inference_in_flight to increment while permit is held (before={base_in_flight}, during={during_in_flight})"
        );
        drop(permit);

        let after = build_health_payload(&service).await;
        assert!(
            after["inference_in_flight"].as_u64().unwrap() < during_in_flight,
            "Expected inference_in_flight to decrement after permit drop"
        );
    }
}
