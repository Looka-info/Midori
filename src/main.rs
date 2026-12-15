mod auth;
mod config;
mod db;
mod llm;
mod server;
mod tools;

use config::Config;
use db::Database;
use llm::OllamaClient;
use server::{build_router, AppState};
use std::net::SocketAddr;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("midori=info".parse().unwrap()))
        .init();

    let cfg = Config::load();
    let db = Database::open(&cfg.data_dir.join("midori.db")).expect("open SQLite database");
    let ollama = OllamaClient::new(&cfg.ollama_url);

    let addr: SocketAddr = format!("{}:{}", cfg.host, cfg.port)
        .parse()
        .expect("valid host:port");

    tracing::info!("Midori starting on http://{addr}");
    tracing::info!(
        "Chat model: {} | Coder model: {}",
        cfg.chat_model,
        cfg.coder_model
    );
    if cfg.pin == "4242" {
        tracing::warn!("Using default MIDORI_PIN=4242. Set MIDORI_PIN in .env for security.");
    }

    let state = Arc::new(AppState {
        config: cfg,
        db,
        ollama,
    });

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("bind TCP listener");
    axum::serve(listener, app).await.expect("serve axum");
}
