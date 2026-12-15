mod auth;
mod config;
mod db;
mod llm;
mod security;
mod server;
mod skydive;
mod tools;
mod tray;
mod update;

use chrono::Utc;
use config::Config;
use db::Database;
use llm::OllamaClient;
use serde_json::json;
use server::{build_router, AppState};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::broadcast;
use tracing_subscriber::EnvFilter;

fn main() {
    // MCP server mode: stdio JSON-RPC for security tools, no tray, no
    // web server. Usage: midori.exe --mcp
    if std::env::args().any(|arg| arg == "--mcp") {
        let cfg = Config::load();
        let db = Database::open(&cfg.data_dir.join("midori.db")).expect("open SQLite database");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(security::run_mcp_server(db));
        return;
    }

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("midori=info".parse().unwrap()))
        .init();

    let cfg = Config::load();
    let port = cfg.port;
    let db = Database::open(&cfg.data_dir.join("midori.db")).expect("open SQLite database");
    let ollama = OllamaClient::new(&cfg.ollama_url);
    let (events_tx, _) = broadcast::channel::<serde_json::Value>(64);

    let addr: SocketAddr = format!("{}:{}", cfg.host, cfg.port)
        .parse()
        .expect("valid host:port");

    tracing::info!(
        "Midori {} starting on http://{addr}",
        update::CURRENT_VERSION
    );
    tracing::info!(
        "Chat model: {} | Coder model: {}",
        cfg.chat_model,
        cfg.coder_model
    );
    if cfg.trusted_full_access_default {
        tracing::warn!(
            "MIDORI_TRUSTED_FULL_ACCESS is on: risky PC actions run without an approval tap until the mode is turned off in the UI."
        );
    }
    if cfg.pin == "4242" {
        tracing::warn!("Using default MIDORI_PIN=4242. Set MIDORI_PIN in .env for security.");
    }

    let state = Arc::new(AppState {
        config: cfg,
        db,
        ollama,
        events_tx,
        skydive: Arc::new(skydive::SkydiveControl::new()),
        update_info: Arc::new(std::sync::RwLock::new(None)),
    });

    // Run Tokio + Axum server + reminder ticker on a background thread
    // so the main thread can pump the Windows tray icon message loop.
    let server_state = state.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(async move {
            // Background reminder & timer ticker
            let ticker_state = server_state.clone();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
                loop {
                    interval.tick().await;
                    let now = Utc::now().to_rfc3339();
                    if let Ok(due) = ticker_state.db.due_reminders(&now) {
                        for r in due {
                            let _ = ticker_state.db.mark_reminder_fired(r.id);
                            let _ = ticker_state.events_tx.send(json!({
                                "type": "reminder_due",
                                "id": r.id,
                                "text": r.text,
                                "due_at": r.due_at
                            }));
                        }
                    }
                }
            });

            // One silent update check shortly after startup. Failure
            // (offline, no release yet) is ignored; the UPDATE button
            // simply stays hidden.
            if !server_state.config.disable_update_check {
                let update_state = server_state.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
                    if let Ok(info) =
                        update::check_latest(&update_state.config.update_repo).await
                    {
                        if info.update_available {
                            tracing::info!(
                                "Midori update available: {} (current {})",
                                info.latest,
                                info.current
                            );
                            let _ = update_state.events_tx.send(json!({
                                "type": "update_available",
                                "current": info.current,
                                "latest": info.latest,
                                "release_url": info.release_url,
                                "notes": info.notes,
                            }));
                        }
                        if let Ok(mut guard) = update_state.update_info.write() {
                            *guard = Some(info);
                        }
                    }
                });
            }

            let app = build_router(server_state);
            let listener = tokio::net::TcpListener::bind(addr)
                .await
                .expect("bind TCP listener");
            axum::serve(listener, app).await.expect("serve axum");
        });
    });

    tray::run_tray_loop(port);
}
