mod auth;
mod config;
mod db;
mod llm;
mod server;
mod skydive;
mod tools;
mod tray;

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

    tracing::info!("Midori starting on http://{addr}");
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

            let app = build_router(server_state);
            let listener = tokio::net::TcpListener::bind(addr)
                .await
                .expect("bind TCP listener");
            axum::serve(listener, app).await.expect("serve axum");
        });
    });

    tray::run_tray_loop(port);
}
