use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub pin: String,
    pub host: String,
    pub port: u16,
    pub secret: Vec<u8>,
    pub ollama_url: String,
    pub chat_model: String,
    pub coder_model: String,
    pub vision_model: String,
    pub data_dir: PathBuf,
    pub screenshots_dir: PathBuf,
}

impl Config {
    pub fn load() -> Self {
        if dotenvy::dotenv().is_err() {
            let manifest_env = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".env");
            let _ = dotenvy::from_path(&manifest_env);
        }

        let base_dir = if PathBuf::from("static").exists() {
            PathBuf::from(".")
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        };
        let data_dir = base_dir.join("data");
        let screenshots_dir = data_dir.join("screenshots");
        let _ = fs::create_dir_all(&screenshots_dir);

        let secret = match std::env::var("MIDORI_SECRET") {
            Ok(s) if !s.trim().is_empty() => s.into_bytes(),
            _ => load_or_create_secret(&data_dir.join(".secret")),
        };

        Self {
            pin: std::env::var("MIDORI_PIN").unwrap_or_else(|_| "4242".to_string()),
            host: std::env::var("MIDORI_HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
            port: std::env::var("MIDORI_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(8420),
            secret,
            ollama_url: std::env::var("OLLAMA_BASE_URL")
                .unwrap_or_else(|_| "http://localhost:11434".to_string())
                .trim_end_matches('/')
                .to_string(),
            chat_model: std::env::var("MIDORI_CHAT_MODEL")
                .unwrap_or_else(|_| "huihui_ai/qwen3-abliterated:4b".to_string()),
            coder_model: std::env::var("MIDORI_CODER_MODEL")
                .unwrap_or_else(|_| "qwen2.5-coder:3b".to_string()),
            vision_model: std::env::var("MIDORI_VISION_MODEL")
                .unwrap_or_else(|_| "qwen2.5vl:3b".to_string()),
            data_dir,
            screenshots_dir,
        }
    }
}

fn load_or_create_secret(path: &PathBuf) -> Vec<u8> {
    if let Ok(existing) = fs::read_to_string(path) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return trimmed.as_bytes().to_vec();
        }
    }
    let generated = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let _ = fs::write(path, &generated);
    generated.into_bytes()
}
