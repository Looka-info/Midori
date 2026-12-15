<p align="center">
  <img src="docs/banner.svg" alt="Midori, your local AI assistant" width="100%" />
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-axum%20%2B%20tokio-dea584?style=flat-square&logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/Ollama-local%20GPU-34d399?style=flat-square" alt="Ollama" />
  <img src="https://img.shields.io/badge/chat-abliterated-0e9f6e?style=flat-square" alt="Abliterated chat model" />
  <img src="https://img.shields.io/badge/platform-Windows-2b6cb0?style=flat-square" alt="Windows" />
  <img src="https://img.shields.io/badge/cloud-none-26332c?style=flat-square" alt="No cloud" />
</p>

**Midori** is a local, GPU-powered Jarvis assistant written in **Rust** and
controlled from your phone through a mobile web app (PWA) over Wi-Fi or
Tailscale. She talks, she sees photos and your screen, remembers you across
chats, searches the web with sources, speaks reminders aloud, and runs your
PC: music, volume, clipboard, files, apps, and terminal commands. She lives
in your Windows tray and can start with Windows. Her brain is an
**abliterated** model running on your own GPU through Ollama. No cloud
account and no API key; only web searches leave your PC, when you ask for one.

- [What she can do](#what-she-can-do)
- [How it works](#how-it-works)
- [Models](#models)
- [Install](#install)
- [Quick start](#quick-start)
- [Auto-update](#auto-update)
- [Chat UI](#chat-ui)
- [Memory, web search, and reminders](#memory-web-search-and-reminders)
- [Voice talk](#voice-talk)
- [Eyes: photos and screen](#eyes-photos-and-screen)
- [Security mode](#security-mode-decepticon-style)
- [Computer use](#computer-use-skydive-style)
- [PC control and tools](#pc-control-and-tools)
- [Always on: tray and auto start](#always-on-tray-and-auto-start)
- [Configuration](#configuration)
- [Safety model](#safety-model)
- [Project structure](#project-structure)
- [Troubleshooting](#troubleshooting)
- [Roadmap](#roadmap)

## What she can do

| Sense | What it means | Try saying |
| --- | --- | --- |
| 💬 **Chat** | Muse style chat with a live thinking card, streamed thinking, streamed answers, markdown and code blocks | "Explain WebSockets like I am five" |
| 🗂️ **Saved chats** | Multiple chats with auto titles, switch, delete, stop a reply mid stream, regenerate the last answer | Tap **Chats**, or **+ New** |
| 🧠 **Memory** | Long term facts and preferences kept across every chat and restart, forget on command | "Remember my portfolio is mumer.info" |
| 🌐 **Web search** | Live DuckDuckGo results with titles, snippets, and source URLs she cites | "Search today's biggest AI news" |
| ⏰ **Reminders** | Timers and reminders stored in SQLite, announced in chat and spoken aloud when due | "Remind me in 20 minutes to stretch" |
| 🍃 **Always on** | Windows tray icon with Open, Start with Windows, and Quit | Right click the tray icon |
| 🎙️ **Voice** | Hands-free conversation: she listens, answers out loud, then the mic reopens by itself | Tap the mic and just talk |
| 👁️ **Eyes** | Send her a photo, or ask what is on your PC screen; she reads text and errors | "What is on my screen?" |
| 🎵 **Media** | Play, pause, next, previous, stop through real Windows media keys | "Pause the music" |
| 🔊 **Volume** | Up, down, mute, or set an approximate percent | "Set volume to 40" |
| 📋 **Clipboard** | Read your clipboard, or copy text to it with your approval | "Copy my portfolio link" |
| 🖥️ **PC** | CPU, GPU, RAM and disk stats, screenshots, files, processes, open apps | "Check my GPU stats" |
| ⌨️ **Terminal** | Run commands and bring back the output, only after your approval tap | "Run git status in my project" |
| 🛡️ **Security mode** | Fuller Decepticon console: 16 agents, plan, DNS and email policy, subdomains, ports, TLS, crawl, API surface, exposure, headers, score, graph, history, retest diff, red/blue modes, sandbox tools, MCP server, report download | Open SECURITY tab, name your target |
| 🖱️ **Computer use** | Skydive style: she looks at your screen, clicks, types, and scrolls step by step until the task is done | "Open the browser and search today's AI news" |
| 🪂 **Skydive clone** | Live session with overlay banner, teach annotations, mid-task steering, mouse takeover, Esc twice to stop, speed modes, safety pause, session replay | Tap **SPEED** or **SESSIONS** |
| 🔓 **Trusted full access** | Owner toggle that pre-approves risky PC actions: no approval taps, longer computer tasks, every action still logged | Tap **FULL ACCESS OFF** |
| 📦 **Installer and auto-update** | One-click Windows installer, one-line install script, checksum-verified in-app updates that keep your settings and data | Tap **UPDATE** when it appears |
| 🧑‍💻 **Coding** | A dedicated coder model handles code questions | "Write a debounce function" |

## How it works

<p align="center">
  <img src="docs/architecture.svg" alt="Midori architecture: phone PWA, Rust server, Ollama models, Windows PC tools" width="100%" />
</p>

One Rust server (`axum` + `tokio`) runs on your PC and serves everything: the
phone web app, PIN login, the chat WebSocket, screenshots, saved chats, long
term memories, and reminders (`rusqlite`, WAL mode). A background ticker
checks every 2 seconds for due reminders and broadcasts them to connected
clients, while the main thread runs the Windows tray icon. The chat model
decides when to use a tool. Safe tools run instantly; risky ones wait for
your approval tap on the phone, with the exact command or text shown first,
unless you turn on trusted full-access mode (below), which pre-approves them.

A single turn looks like this:

```mermaid
sequenceDiagram
    participant You
    participant Phone as Phone PWA
    participant Midori as Rust server
    participant Brain as Ollama (GPU)
    participant PC as Windows PC

    You->>Phone: Talk, type, or send a photo
    Phone->>Midori: WebSocket message
    alt Photo attached
        Midori->>Brain: Vision model looks at it
        Brain-->>Midori: Vision report
    end
    Midori->>Brain: Chat model thinks (streamed live)
    Brain-->>Phone: Thinking, steps, answer tokens
    opt Tool needed
        Brain->>Midori: Tool call
        alt Risky tool
            Midori->>Phone: Approval card
            You->>Phone: Approve
        end
        Midori->>PC: Run tool
        PC-->>Midori: Result
        Midori->>Brain: Result, final answer
    end
    Brain-->>Phone: Answer, spoken out loud
```

## Models

Tuned for a **GTX 1660 SUPER (6 GB VRAM)**. One model loads at a time
(`OLLAMA_MAX_LOADED_MODELS=1`), so switching between chat, coder, and vision
adds a few seconds while the GPU swaps.

| Role | Model | Job | Approx. size |
| --- | --- | --- | --- |
| 🧠 Chat and tool router | `huihui_ai/qwen3-abliterated:4b` | Conversation, thinking, deciding which tool to call. Uncensored by design | ~2.5 GB |
| 🧑‍💻 Coder | `qwen2.5-coder:3b` | Code, scripting, and debugging questions | ~1.9 GB |
| 👁️ Eyes | `qwen2.5vl:3b` | Photos and screenshots, including reading screen text | ~3.2 GB |

```mermaid
xychart-beta
    title "Model size vs 6 GB VRAM (approx. GB)"
    x-axis ["Chat 4b", "Coder 3b", "Vision 3b", "VRAM limit"]
    y-axis "GB" 0 --> 7
    bar [2.5, 1.9, 3.2, 6.0]
```

Models are stored on `G:\OllamaModels`
(`OLLAMA_MODELS=G:\OllamaModels`). Every model is swappable in `.env`, see
[Configuration](#configuration). The chat model stays abliterated unless you
change it yourself.

## Install

No Rust needed. Pick one:

**Installer (easiest).** Download `Midori-Setup-<version>.exe` from the
[latest release](https://github.com/Looka-info/Midori/releases/latest) and
run it. Per-user install to `%LOCALAPPDATA%\Midori`, no admin. It offers a
Start Menu shortcut, optional desktop shortcut, optional Start with
Windows, and can run the Ollama model setup for you. Upgrading never
overwrites your `.env` or `data` folder.

**One-liner.** Open PowerShell and run:

```powershell
irm https://raw.githubusercontent.com/Looka-info/Midori/main/install.ps1 | iex
```

It downloads the latest release, verifies the SHA256 checksum, installs to
the same folder, preserves your `.env` and `data`, sets up Ollama and her
models, and launches her. Run it as a file to pass `-StartWithWindows` or
`-SkipOllama`.

**Zip.** Download `Midori-<version>-windows-x64.zip` from the release,
extract it anywhere, copy `.env.example` to `.env`, set your PIN, run
`setup_ollama.ps1` once, then start `midori.exe`.

Then open `http://localhost:8420` on the PC, or `http://<YOUR-PC-IP>:8420`
on your phone over the same Wi-Fi or Tailscale, and unlock with your PIN.
Change `MIDORI_PIN` in `.env` from the default `4242`.

> Honest notes: the first release exists only after a `v*` tag is pushed
> (see [Releasing](#releasing-for-the-owner)). The installer and exe are
> not code-signed yet, so Windows SmartScreen may warn on first run.
> Choose **More info**, then **Run anyway**, only for files downloaded
> from this repo, and check them against `SHA256SUMS.txt` if you want
> proof they are intact.

## Auto-update

Midori checks GitHub Releases once, about 20 seconds after startup. When a
newer version exists, an **UPDATE** button appears in the app with the
release notes. Tap it and she downloads the Windows zip, verifies its
SHA256 against the release `SHA256SUMS.txt`, stages it, restarts herself,
and swaps the files. Your `.env`, chats, memories, reminders and settings
in `data` are never touched, and the previous exe is kept as
`midori.exe.bak`. The log lives at `data/updates/update.log`. Dev builds
running from `target/debug` refuse to self-update. Set
`MIDORI_DISABLE_UPDATE_CHECK=1` to turn the check off, or
`MIDORI_UPDATE_REPO=owner/repo` to point it at a fork.

### Releasing (for the owner)

Releases are built by GitHub Actions on Windows: tests, release build,
Inno Setup installer, zip, and checksums, published to GitHub Releases.

```powershell
# bump version in Cargo.toml first, then:
git tag v0.4.0
git push origin v0.4.0
```

Watch the **Release** workflow in the Actions tab. When it finishes, the
installer, zip and `SHA256SUMS.txt` are on the Releases page, and every
installed Midori will offer the update. CI also runs `cargo check`,
`cargo test` and a JS syntax check on every push and pull request to
`main`, so the unit tests finally execute on real Windows.

## Quick start (build from source)

1. Run the setup script. It installs Ollama if needed and pulls all three
   models to `G:\OllamaModels`:
   ```powershell
   .\setup_ollama.ps1
   ```
2. Copy `.env.example` to `.env` and change `MIDORI_PIN` (default is `4242`).
3. Build and run Midori:
   ```powershell
   cargo run --release
   ```
4. Open `http://<YOUR-PC-IP>:8420` on your phone (or
   `http://localhost:8420` on the PC), unlock with your PIN, and tap
   **Add to Home Screen** to install her like an app.

> First build downloads Rust crates and takes a few minutes. After that she
> starts in seconds, and her tray icon appears near the Windows clock. Right
> click it for **Open Midori**, **Start with Windows**, and **Quit**. For auto
> start, enable it from the built `target\release\midori.exe` so Windows
> points at the release binary.

## Chat UI

The app shell follows the design Umer supplied: a sidebar on desktop and a
bottom nav on the phone with **Home** (greeting, conversation search, filter
chips, quick actions, pinned threads, recent chats with real message counts),
**Chat**, **Security**, **Models** (your real Ollama models, sizes, loaded
state, and pull commands for missing ones; no tiers or token allowances), and
**Settings** (engine, full access, Skydive speed, voice, theme, updates,
welcome guide). Light theme is the default with a persisted dark toggle. A
first-run welcome guide checks Ollama and your models live, then stays out of
the way. Every control is wired to the real backend; there are no decorative
toggles.

The chat itself is a Muse style chat: your messages sit in bubbles on the
right, Midori answers in plain text with her leaf avatar, and while she works
you see a live thinking card with an elapsed timer, the steps she is taking
(thinking, looking, running a tool, asking the coder), her streamed thinking
text, and then the answer streaming in token by token. Tap the thinking card
header to expand or collapse it. Answers render markdown, code blocks,
photos, and screenshots, with **Copy** and **Listen** buttons under each
reply, plus **Regenerate** to redo the last answer. While she is generating,
the square **Stop** button in the composer cancels the turn. **Chats** in the
top bar opens your saved chats: each one keeps its own history, gets an auto
title from your first message, and can be switched to or deleted. **+ New**
starts a fresh chat, and **Clear** wipes only the current chat, never your
long term memory. The home screen greets you by time of day and offers
one-tap chips: talk, PC stats, screen check, use my PC, screenshot, running
apps, pause music.

## Memory, web search, and reminders

- **Long term memory.** Tell her "remember ..." or share a preference, goal,
  or detail worth keeping, and she saves it with `remember_fact`. Saved
  memories are loaded into every chat, so a brand new conversation still
  knows you. Say "forget ..." and she removes the matching memory with
  `forget_fact`. Memories live in the same local SQLite database as your
  chats; clearing a chat does not erase them.
- **Web search with sources.** Ask about current events or anything she is
  unsure of and she searches DuckDuckGo (`web_search`), then answers with
  the source URLs cited as links. This is the one feature that talks to the
  internet: the search query goes to DuckDuckGo, nothing else does. No API
  key needed.
- **Reminders and timers.** "Remind me in 20 minutes", "set a timer for 90
  seconds", or give her a date and time. Reminders are stored in SQLite, so
  they survive restarts. When one comes due, it lands in the chat and she
  speaks it aloud, even if voice replies are toggled off, as long as the app
  is open and connected. Ask "what reminders do I have?" to list them, or
  "cancel reminder 3" to drop one.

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
  point, with the rest left in the chat. Approval requests are spoken too,
  so you hear what she wants to run.
- **Phone mic catch:** browsers only allow the microphone in a secure
  context, meaning HTTPS or localhost. Over plain `http://<PC-IP>:8420` on
  your phone the mic may be blocked, while spoken replies still work. Fixes:
  open Midori through Tailscale HTTPS, or in Android Chrome open
  `chrome://flags/#unsafely-treat-insecure-origin-as-secure`, add
  `http://<PC-IP>:8420`, relaunch Chrome, and allow the microphone.

## Eyes: photos and screen

Midori can see. Two ways:

- **Send her a photo.** Tap the photo button in the composer, pick a picture
  from your phone, ask about it or just send. She looks at it with the vision
  model (`qwen2.5vl:3b`), reads any text in it, and answers in her own voice.
  Photos are shrunk to 1280px on the phone first so she stays fast, and they
  stay in your chat history on your PC.
- **Ask about your screen.** "What is on my screen?", "read that error",
  "which window is open?" She takes a screenshot, looks at it herself, and
  tells you what she sees. The screenshot also appears in the chat. Asking
  for "a screenshot" still just sends you the picture.

The vision model is a separate download, about 3.2 GB. Run
`setup_ollama.ps1` again to pull it, or `ollama pull qwen2.5vl:3b`. If it is
missing, Midori tells you exactly that instead of guessing what a photo
shows. Everything stays local: photos are never uploaded anywhere.

## Security mode, Decepticon style

The Security view is an operator console inside the shell, inspired by
[Decepticon](https://github.com/BitterSecurity/Decepticon): grid backdrop,
monospace labels, CHAT and SECURITY mode tabs. Flip to **SECURITY** for a
16-agent operation console with a red team / blue team toggle, a live agent
roster, hardening score, operation plan, knowledge graph, history, retest
diff, sandbox tools, and a markdown report download.

Scope is strict by design: **one host, yours or authorized, confirmed by
your checkbox** before anything runs. The boundary is non-negotiable:
recon, exposure, configuration and defensive checks only. No exploitation,
brute force, credential attacks, C2, shells, privilege escalation, lateral
movement, payloads, or bypass tooling. Sensitive paths are checked with
HEAD requests only, so their bodies are never downloaded.

The 16 agents each do real work and report live status:

| Agent | Work |
| --- | --- |
| Orchestrator | Scope lock and authorization gate |
| Planner | Operation plan: scope, rules of engagement, phases, rate limits, stop conditions |
| Recon | System resolver IPs and attack surface seed |
| DNS | A, AAAA, CNAME, MX, TXT, NS, CAA via DNS over HTTPS (Cloudflare public resolver), CAA and nameserver checks |
| Subdomain | About 40 common names under your registrable domain, DNS resolution only, never probed |
| Port | 32 common ports with service names; banner read only where the server speaks first |
| TLS | Certificate subject, issuer, expiry, SAN, protocol and cipher via openssl, or the Windows .NET fallback; honest "unavailable" when neither works |
| Web | Homepage, fingerprint and CDN detection, mixed content, forms, JS/CSS asset inventory, HTTP to HTTPS redirect |
| Crawler | robots.txt, sitemap.xml, security.txt, same-host depth 1 crawl capped at 30 pages with a status map |
| API Surface | Common API, swagger, openapi and graphql paths by status only, plus OPTIONS methods |
| Exposure | Expanded sensitive-path list by HEAD status, cache-control on sensitive pages, directory listing markers |
| Headers | Security headers, deep CSP analysis, HSTS strength, cookie flags, CORS |
| Email Security | MX, SPF and DMARC policy parsing, common DKIM selectors |
| Analyst | Severity ranking, transparent hardening score, retest diff vs the previous operation |
| Blue Team | Remediation checklist per finding and a priority queue |
| Reporter | Markdown report: plan, score, findings table, graph summary, diff, agent log |

Every operation is saved in SQLite (`sec_operations`, `sec_findings`,
`sec_entities`, `sec_relations`). The knowledge graph links host, IPs,
subdomains, ports, services, URLs, technologies and findings, rendered as
grouped entities plus an SVG node view. Reopen any past operation from
history, and retests show new, fixed, and still-present findings by stable
finding key. The hardening score starts at 100 and deducts per severity
with caps, and the formula is printed in every report. Red mode frames the
verdict as analyst risk; blue mode frames it as defense and remediation,
with a fallback verdict if your local model is offline. You can also just
ask in chat: "scan my site mumer.info", or "blue team check mumer.info".
She shows an approval card first, same as every risky tool.

### Optional sandbox tools

The SECURITY panel detects Docker, WSL, nmap, whatweb, and nuclei and
shows honestly what is installed, with install hints. Docker and WSL are
detection only; Midori never pulls images or starts containers. The three
runnable tools are allowlisted with fixed read-only arguments and no shell:
nmap service/version scan of the scope host top ports, whatweb fingerprint,
and nuclei with safe ssl/headers/misconfig templates only, rate limited,
intrusive tags excluded. The target must equal the authorized scope host,
the authorization checkbox is required, and each run needs your approval
unless trusted full-access mode is on. Output is capped and stored as
evidence on the operation. If a tool is missing, the panel says so; output
is never faked.

### MCP server mode

Midori can serve her security tools to MCP clients over stdio:

```powershell
midori.exe --mcp
```

Tools: `security_plan`, `security_scan` (requires `authorized: true`),
`security_operations`, and `security_report`. Example client config:

```json
{
  "mcpServers": {
    "midori-security": {
      "command": "C:\\Users\\you\\AppData\\Local\\Midori\\midori.exe",
      "args": ["--mcp"]
    }
  }
}
```

Honest gaps vs full Decepticon: no Kali sandbox execution, no exploitation
or post-exploitation agents, no interactive shells, and the local 4B model
writes shorter verdicts than a cloud model. That is deliberate. This mode
is a local, authorized, defensive operator console on your own models.

## Computer use: the Skydive clone

Midori copies OpenAI's Skydive feature for feature, for Windows, running
on your own GPU. Give her a task in plain words:

> "Open the browser and search for today's biggest AI news"
> "Open Spotify and play my liked songs"
> "Show me where the export button is in this app"

She shows an approval card first (unless trusted full-access mode is on),
then the session runs live. How each Skydive feature maps:

| Skydive feature | Midori version |
| --- | --- |
| Live video feed of the desktop | Continuous frame loop with change detection: if the screen has not changed since the last action, she waits and looks again instead of acting on a stale frame. Frames are resized per speed mode and the vision model stays warm |
| Talk or type, switch mid-session | Voice and text both work. Anything you say or type during a session becomes a steering note, cancels the pending action, and she replans. The phone shows a SKYDIVE LIVE steer bar with a Stop button |
| On-screen annotations, learn by watching | A click-through overlay draws an amber circle and label on your PC screen. Ask "show me where..." and she annotates instead of clicking. A session banner sits at the top of the screen while she drives |
| Move your mouse to take over | If the cursor moves far from where Midori left it, she stops at once and hands control back |
| Press Escape twice to end | A native key watcher ends the session on a double Escape. The phone Stop button does the same |
| Default and Fastest speed modes | Tap **SPEED** in the app. Default: 1280px frames, UI Automation control list for grounding, 600ms settle. Fastest: 960px frames, no control list, 250ms settle. The choice is saved on your PC |
| Safety pause before send or delete | Send, submit, delete, pay, password and captcha actions get a 5 second countdown drawn on screen and reported to your phone. Stop cancels the session, steering cancels just that action. Trusted-mode file delete and shutdown get the same pause |
| Session review | Every session is saved with a screenshot, action and reason per step. Tap **SESSIONS** in the app to replay it |

Grounding is stronger than pixels alone: on Default speed she reads the
foreground window's real controls through Windows UI Automation (name,
type, percent center) and clicks those centers. Multi-monitor desktops
are stitched into one frame and coordinates cover the whole virtual
desktop. Drag, zoom crops for small targets, and teach annotations are
all first-class actions.

Guardrails: maximum **15 steps** per task (**50** in trusted full-access
mode), one action at a time, and she stops instead of guessing when the
screen asks for a password, payment, or captcha. Typing pastes through
the clipboard and restores what was there.

The honest limit is speed. Skydive streams live video into a large cloud
model. Midori runs a 4B chat model and a 3B vision model on a 6 GB GPU,
one at a time, so each look takes seconds, not milliseconds. The session
shape is the same, the reflexes are local. That is the trade for no
cloud, no account, and your screen never leaving your PC.

## PC control and tools

Midori runs your PC from chat or voice. Tools split into two groups: safe
ones run instantly, risky ones show an approval card with the exact action
and wait for your tap, unless trusted full-access mode is on.

| Tool | What it does | Approval |
| --- | --- | --- |
| `get_system_stats` | CPU, RAM, disks, NVIDIA GPU (VRAM, temperature, use) | Instant |
| `take_screenshot` | Send a desktop screenshot to your phone | Instant |
| `look_at_screen` | Screenshot plus vision report of what is on screen | Instant |
| `media_control` | Play/pause, next, previous, stop (real media keys) | Instant |
| `volume_control` | Volume up, down, mute, set approximate percent | Instant |
| `clipboard_read` | Read the text on your clipboard | Instant |
| `list_dir`, `read_file`, `search_files` | Browse and read files | Instant |
| `list_processes` | Top running processes | Instant |
| `ask_coder` | Hand a coding task to the coder model | Instant |
| `remember_fact`, `forget_fact` | Save or remove a long term memory kept across chats | Instant |
| `web_search` | DuckDuckGo search with titles, snippets, and source URLs | Instant |
| `set_reminder`, `list_reminders`, `cancel_reminder` | Timers and reminders she speaks aloud when due | Instant |
| `security_scan` | Full 16-agent authorized operation on one host, red or blue mode, saved report and graph | **Your tap** |
| `computer_task` | Skydive session: look, click, drag, type, annotate, zoom, steer mid-task, up to 15 steps (50 trusted) | **Your tap** |
| `annotate_screen`, `clear_annotations` | Draw or remove a teach-mode circle and label on the PC screen | Instant |
| `list_ui_controls` | Foreground window controls via UI Automation, with percent centers | Instant |
| `clipboard_write` | Copy text to your clipboard | **Your tap** |
| `run_command` | Run a `cmd` command, output and exit code returned, 30s default timeout (max 120s) | **Your tap** |
| `write_file`, `delete_file` | Create or delete a file | **Your tap** |
| `open_app`, `kill_process` | Open an app or target, kill a process | **Your tap** |
| `system_power` | Lock, sleep, or shut down the PC | **Your tap** |

Media and volume use the real Windows media keys, so they work with Spotify,
YouTube, VLC, and anything else that listens to those keys. Commands run
hidden, with no console window flashing on your screen.

## Trusted full-access mode

Tap **FULL ACCESS OFF** next to the CHAT / SECURITY tabs and confirm. That is
you, the owner, pre-approving risky PC actions:

- Terminal commands, file write/delete, open/kill apps, clipboard write,
  power actions, security scans and computer use run **without an approval
  card**, and the result goes straight back to Midori so she keeps working
  in the same turn (up to 12 tool rounds instead of 5).
- Computer-use tasks get **50 steps** instead of 15.
- An amber banner stays on screen while the mode is on, on every connected
  device, and tapping **FULL ACCESS ON** turns it off at once. The choice is
  saved in SQLite on your PC, so it survives restarts.
- Every risky action is still written to the `actions` audit log with its
  exact summary, arguments and result, and each one appears live in the
  thinking card as `Trusted full access: ...`.
- She still stops for passwords, payments and captchas, security scans stay
  scoped to one authorized host, and she has only the rights of the Windows
  user running her. No admin unless you launch her as administrator.

`MIDORI_TRUSTED_FULL_ACCESS=true` in `.env` sets the starting value before
the toggle is ever used; after that, the saved toggle wins. Keep the PIN
private and keep her on your Wi-Fi or Tailscale only while this is on: anyone
who can unlock Midori can run your PC.

## Always on: tray and auto start

Midori lives in the Windows system tray. Right click her icon for:

- **Open Midori**: opens `http://127.0.0.1:8420` in your browser (your
  configured port).
- **Start with Windows**: a checkbox that adds or removes her from the
  current user's Windows Run registry key
  (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`), pointing at the
  executable you launched. No admin rights needed. Enable it from the
  release binary (`target\release\midori.exe`) so the path stays valid.
- **Quit**: stops Midori completely.

The server and reminder ticker run on a background thread, so she keeps
serving your phone and firing reminders while the tray icon sits quietly by
the clock.

## Configuration

Copy `.env.example` to `.env`. Everything has a working default except the
PIN, which you should change.

| Variable | Default | Meaning |
| --- | --- | --- |
| `MIDORI_PIN` | `4242` | PIN to unlock Midori from your phone |
| `MIDORI_HOST` | `0.0.0.0` | Bind address; `0.0.0.0` allows Wi-Fi and Tailscale |
| `MIDORI_PORT` | `8420` | Port she listens on |
| `MIDORI_SECRET` | auto-generated | Signs login cookies; blank creates `data/.secret` |
| `OLLAMA_BASE_URL` | `http://localhost:11434` | Where Ollama lives |
| `MIDORI_CHAT_MODEL` | `huihui_ai/qwen3-abliterated:4b` | Chat and tool router |
| `MIDORI_CODER_MODEL` | `qwen2.5-coder:3b` | Coding specialist |
| `MIDORI_VISION_MODEL` | `qwen2.5vl:3b` | Her eyes |
| `MIDORI_TRUSTED_FULL_ACCESS` | `false` | Starting value for trusted full-access mode; the in-app toggle overrides it once used |
| `MIDORI_SKYDIVE_SPEED` | `default` | Starting Skydive speed mode, `default` or `fastest`; the SPEED toggle overrides it once used |
| `MIDORI_UPDATE_REPO` | `Looka-info/Midori` | GitHub repo (owner/repo) auto-update checks for releases |
| `MIDORI_DISABLE_UPDATE_CHECK` | `false` | Set to `1` to turn the background update check off |

## Safety model

- **Local first.** The server, models, chats, memories, reminders, photos,
  and screenshots all live on your PC. Network traffic is your phone to your
  PC, Ollama on localhost, and DuckDuckGo only when a web search runs. The
  search query is the only thing sent out.
- **PIN gated.** Every page and the chat WebSocket require your PIN session.
  Change the default PIN before exposing her beyond your own network, and
  prefer Tailscale over port forwarding.
- **Approvals for anything risky, unless you pre-approve them.** Writing or
  deleting files, copying to the clipboard, running commands, opening or
  killing apps, and power actions wait for your tap, showing the exact
  action first. Trusted full-access mode is the one exception, it is off by
  default, it needs your confirm tap to enable, it shows a permanent banner
  while on, and every action it runs is audit-logged.
- **Never commit secrets.** `.env`, `data/`, screenshots, and built binaries
  are gitignored. Keep it that way: your PIN, session secret, and chat
  database do not belong in a public repo.

## Project structure

```text
Midori/
├── install.ps1           # One-line installer: download, verify, install, launch
├── setup_ollama.ps1      # Install Ollama, pull chat + coder + vision models
├── installer/
│   └── midori.iss        # Inno Setup installer (per-user, preserves .env and data)
├── scripts/
│   └── package.ps1       # Build release zip, installer and SHA256SUMS.txt
├── .github/workflows/
│   ├── ci.yml            # Windows cargo check + test + JS check on push and PR
│   └── release.yml       # Tag v* to build and publish a GitHub Release
├── .env.example          # PIN, port, and model settings
├── docs/
│   ├── banner.svg        # README banner
│   └── architecture.svg  # How it works diagram
├── src/
│   ├── main.rs           # Entry point, server thread, reminder ticker
│   ├── tray.rs           # Windows tray icon, auto start toggle, Quit
│   ├── security.rs       # 16-agent security operations, graph, sandbox, MCP
│   ├── server.rs         # HTTP + WebSocket, chats, memories, reminders, approvals
│   ├── llm.rs            # Ollama client, streaming, coder and vision calls
│   ├── tools.rs          # PC tools, web search, risk levels, tool schemas
│   ├── db.rs             # SQLite chats, messages, memories, reminders, approvals
│   ├── auth.rs           # PIN sessions
│   ├── update.rs         # Auto-update: release check, checksum, staged swap
│   └── config.rs         # .env loading and defaults
└── static/
    ├── index.html        # Phone web app shell
    ├── style.css         # Operator console UI, green chat and red security
    ├── app.js            # Chats, thinking card, stop, regenerate, voice, photos
    └── manifest.json     # PWA install metadata
```

## Troubleshooting

| Problem | Fix |
| --- | --- |
| Status says Ollama offline | Start Ollama, then check `ollama list` shows all three models |
| "Vision model is not downloaded yet" | Run `.\setup_ollama.ps1` again, or `ollama pull qwen2.5vl:3b` |
| Mic does nothing on the phone | Browsers need HTTPS or localhost for the mic; use Tailscale HTTPS or the Chrome insecure-origin flag in [Voice talk](#voice-talk) |
| She is slow when looking at photos | Normal: the GPU swaps the vision model in and the chat model back. One model at a time on 6 GB |
| Phone cannot reach her | Same Wi-Fi or Tailscale, PC firewall allows port 8420, server still running |
| Wrong PIN loop | `MIDORI_PIN` in `.env` is the source of truth; restart after changing it |
| Build fails on screenshot crates | Build on Windows; the screenshot stack needs Windows libraries |
| Reminder never spoke | Keep the app open and connected when it comes due; due reminders broadcast to connected clients only |
| Auto start opens the wrong build | Turn **Start with Windows** off and on again from `target\release\midori.exe` |
| SmartScreen warns on the installer | The exe is not code-signed yet. More info, then Run anyway, only for downloads from this repo |
| UPDATE button never appears | No newer release is published yet, or `MIDORI_DISABLE_UPDATE_CHECK` is on. Check the Releases page |
| Update failed mid-restart | Read `data/updates/update.log`. The old exe is kept as `midori.exe.bak` beside the new one |
| Web search returns nothing | Check the PC internet connection; search uses DuckDuckGo HTML, no API key |

## Roadmap

- [x] Muse style chat with live thinking and streaming
- [x] Voice talk: mic in, spoken replies, hands-free loop
- [x] PC control: media, volume, clipboard, run commands
- [x] Eyes: photo sending and look at screen
- [x] Refined glass UI with time-aware greeting
- [x] Computer use: Skydive style look, click, type loop
- [x] Security mode: fuller Decepticon console, 16 agents, plan, graph, history, retest diff, red/blue modes, sandbox allowlist, MCP server, report export
- [x] Long term memory across chats
- [x] Web search with sources
- [x] Reminders and timers she speaks aloud
- [x] Multiple saved chats, stop and regenerate
- [x] Always on: auto start with Windows, tray icon
- [x] Trusted full-access mode: owner pre-approval, audit log, 50-step computer use
- [x] Full Skydive clone: live session, overlay annotations, steering, mouse takeover, Esc twice, speed modes, safety pause, session replay
- [x] Installer: Inno Setup per-user install, one-line install.ps1, release zip
- [x] Auto-update: GitHub Releases check, SHA256 verification, staged restart swap, .env and data preserved
- [x] CI: Windows cargo check and test plus JS check on every push and PR
- [x] New shell UI: Home, Chat, Security, Models, Settings, welcome guide, light and dark themes, pinned chats

---

<p align="center">
  <i>Midori runs on your GPU, answers to you alone, and keeps your life on your own machine.</i> 🍃
</p>
