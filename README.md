# Midori

Local GPU-powered Jarvis assistant written in **Rust** (`axum` + `tokio` + `sysinfo` + `xcap` + `rusqlite`) and controlled from your phone via a **Mobile Web App (PWA)** over Wi-Fi or Tailscale.

## Models (GTX 1660 SUPER 6 GB VRAM)
- **Uncensored Chat & Tool Router**: `huihui_ai/qwen3-abliterated:4b`
- **Coding Specialist**: `qwen2.5-coder:3b`

Models are stored on `G:\OllamaModels` (`OLLAMA_MODELS=G:\OllamaModels`, `OLLAMA_MAX_LOADED_MODELS=1`).

## Setup
1. Run `.\setup_ollama.ps1` to install Ollama and pull both models to `G:\OllamaModels`.
2. Copy `.env.example` to `.env` and change `MIDORI_PIN` (default is `4242`).
3. Build & run Midori:
   ```powershell
   cargo run --release
   ```
4. Open `http://<YOUR-PC-IP>:8420` on your phone (or `http://localhost:8420` on PC) and tap **Add to Home Screen**.
