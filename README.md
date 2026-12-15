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

## Chat UI

The phone web app is a Muse style chat: your messages sit in bubbles on the
right, Midori answers in plain text with her leaf avatar, and while she works
you see a live thinking card with an elapsed timer, the steps she is taking
(thinking, running a tool, asking the coder model), her streamed thinking
text, and then the answer streaming in token by token. Tap the thinking card
header to expand or collapse it. Answers render markdown, code blocks and
screenshots, with Copy and Listen buttons under each reply.

## Voice talk

Tap the **mic** in the composer (or **Talk to Midori** on the home screen)
and speak. Your words appear live in the composer and send when you pause.
Midori speaks her reply out loud, then the mic reopens by itself, so you can
keep talking hands free. Tap the mic while it is listening to send early, or
tap it with nothing heard to end the voice conversation. Typing also ends it.

- **Voice on / Voice off** in the top bar toggles spoken replies. The choice
  is remembered on that device. **Listen** under any reply replays it.
- Hearing uses the browser speech recognition (Chrome or Edge), speaking
  uses the browser voices, preferring an English female voice. No extra
  downloads, and the abliterated chat model is unchanged.
- Code blocks are not read out, and very long replies are spoken up to a
  point, with the rest left in the chat.
- **Phone mic catch:** browsers only allow the microphone in a secure
  context, meaning HTTPS or localhost. Over plain `http://<PC-IP>:8420` on
  your phone the mic may be blocked, while spoken replies still work. Fixes:
  open Midori through Tailscale HTTPS, or in Android Chrome open
  `chrome://flags/#unsafely-treat-insecure-origin-as-secure`, add
  `http://<PC-IP>:8420`, relaunch Chrome, and allow the microphone.

## PC control

Midori can run your PC from chat or voice. Try: "pause the music", "next
song", "volume up", "set volume to 40", "mute", "what is on my clipboard",
"copy my portfolio link to the clipboard", "run git status in my project".

- **Instant, no approval:** media play/pause, next, previous, stop; volume
  up, down, mute, and set to an approximate percent; reading the clipboard.
  Media and volume use the real Windows media keys, so they work with
  Spotify, YouTube, VLC, and anything else that listens to those keys.
- **Needs your approval tap on the phone:** copying text to the clipboard,
  and running a terminal command. The approval card shows the exact text or
  command before anything happens. Commands run through `cmd`, time out
  after 30 seconds by default (max 120), and return their output and exit
  code to the chat.

## Eyes: photos and screen

Midori can see. Two ways:

- **Send her a photo.** Tap the photo button in the composer, pick a picture
  from your phone, ask about it or just send. She looks at it with the vision
  model (`qwen2.5vl:3b`), reads any text in it, and answers. Photos are
  shrunk to 1280px on the phone first so she stays fast, and they stay in
  your chat history on your PC.
- **Ask about your screen.** "What is on my screen?", "read that error",
  "which window is open?" She takes a screenshot, looks at it herself, and
  tells you what she sees. The screenshot also appears in the chat. Asking
  for "a screenshot" still just sends you the picture.

The vision model is a separate download, about 3.2 GB. Run
`setup_ollama.ps1` again to pull it, or `ollama pull qwen2.5vl:3b`. Your
GPU holds one model at a time, so looking swaps the vision model in and the
chat model back after, which adds a few seconds. Everything stays local on
your PC, nothing is uploaded anywhere. Change the model with
`MIDORI_VISION_MODEL` in `.env` if you want a different one.
