use crate::skydive::SkydiveSpeed;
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
    /// Initial value for trusted full-access mode, used only until the
    /// owner toggles the mode in the UI (the saved setting then wins).
    pub trusted_full_access_default: bool,
    /// Starting Skydive speed mode, used only until the owner toggles
    /// SPEED in the UI (the saved setting then wins).
    pub skydive_speed_default: SkydiveSpeed,
    /// GitHub repo (owner/repo) auto-update checks for releases.
    pub update_repo: String,
    /// Opt out of the background update check entirely.
    pub disable_update_check: bool,
    pub data_dir: PathBuf,
    pub screenshots_dir: PathBuf,
}

impl Config {
    pub fn load() -> Self {
        // Installed builds live next to their .env and data folder, so
        // the exe folder wins. In a source checkout the exe sits in
        // target/debug with no .env.example beside it, and the working
        // directory (the repo root) is the base instead. Never fall
        // back to CARGO_MANIFEST_DIR: in a CI-built release that path
        // points at the build machine, not the owner's PC.
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|p| p.to_path_buf()));
        let installed = exe_dir
            .as_ref()
            .map(|dir| dir.join(".env.example").exists() || dir.join(".env").exists())
            .unwrap_or(false);
        let base_dir = if installed {
            exe_dir.clone().unwrap()
        } else if PathBuf::from("static").exists() {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        } else {
            exe_dir.unwrap_or_else(|| PathBuf::from("."))
        };

        if dotenvy::from_path(base_dir.join(".env")).is_err() {
            let _ = dotenvy::dotenv();
        }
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
            trusted_full_access_default: parse_env_bool(
                std::env::var("MIDORI_TRUSTED_FULL_ACCESS").ok().as_deref(),
            ),
            skydive_speed_default: SkydiveSpeed::parse(
                std::env::var("MIDORI_SKYDIVE_SPEED").ok().as_deref(),
            ),
            update_repo: std::env::var("MIDORI_UPDATE_REPO")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| crate::update::DEFAULT_UPDATE_REPO.to_string()),
            disable_update_check: parse_env_bool(
                std::env::var("MIDORI_DISABLE_UPDATE_CHECK").ok().as_deref(),
            ),
            data_dir,
            screenshots_dir,
        }
    }
}

/// Parse a boolean env value. Anything unrecognised stays off, so a typo
/// can never silently enable full PC access.
pub fn parse_env_bool(value: Option<&str>) -> bool {
    matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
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

#[cfg(test)]
mod tests {
    use super::parse_env_bool;

    #[test]
    fn trusted_mode_env_parsing_defaults_off() {
        assert!(parse_env_bool(Some("true")));
        assert!(parse_env_bool(Some(" ON ")));
        assert!(parse_env_bool(Some("1")));
        assert!(!parse_env_bool(Some("false")));
        assert!(!parse_env_bool(Some("banana")));
        assert!(!parse_env_bool(None));
    }
}
