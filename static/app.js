const loginScreen = document.getElementById("login-screen");
const appScreen = document.getElementById("app-screen");
const loginForm = document.getElementById("login-form");
const pinInput = document.getElementById("pin-input");
const loginError = document.getElementById("login-error");
const statusPill = document.getElementById("status-pill");
const chatLog = document.getElementById("chat-log");
const chatColumn = document.getElementById("chat-column");
const chatForm = document.getElementById("chat-form");
const msgInput = document.getElementById("msg-input");
const sendBtn = document.getElementById("send-btn");
const stopBtn = document.getElementById("stop-btn");
const chatsBtn = document.getElementById("chats-btn");
const newChatBtn = document.getElementById("new-chat-btn");
const chatsPanel = document.getElementById("chats-panel");
let currentChatId = localStorage.getItem("midori_chat_id") || "default";
const micBtn = document.getElementById("mic-btn");
const photoBtn = document.getElementById("photo-btn");
const photoInput = document.getElementById("photo-input");
const photoPreview = document.getElementById("photo-preview");
const photoPreviewImg = document.getElementById("photo-preview-img");
let pendingPhoto = null; // { b64, dataUrl } waiting to send
const voiceBtn = document.getElementById("voice-btn");
const trustedBtn = document.getElementById("trusted-btn");
const trustedBanner = document.getElementById("trusted-banner");
let trustedFullAccess = false;
const speedBtn = document.getElementById("speed-btn");
const sessionsBtn = document.getElementById("sessions-btn");
const sessionsPanel = document.getElementById("sessions-panel");
const steerBar = document.getElementById("steer-bar");
const steerInput = document.getElementById("steer-input");
const updateBtn = document.getElementById("update-btn");
const modeMeta = document.getElementById("mode-meta");
let currentVersion = "";
let pendingUpdate = null; // { latest, notes, release_url }
let skydiveSpeed = "default";
const composerHint = document.getElementById("composer-hint");
const DEFAULT_HINT = composerHint.textContent;

let ws = null;
let loggingOut = false;
let live = null; // the assistant turn currently thinking / streaming

const LEAF_SVG = `<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 21c-4.5-1.6-7-5-7-9.5C5 7 8 3.8 12 3c4 .8 7 4 7 8.5 0 4.5-2.5 7.9-7 9.5Z" fill="currentColor" opacity=".28"/><path d="M12 21V8m0 0c-1.8.2-3.2-.7-4-2.4C9.8 5.4 11.4 6.2 12 8Zm0 0c1.8.2 3.2-.7 4-2.4C14.2 5.4 12.6 6.2 12 8Z" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;

async function init() {
  try {
    const res = await fetch("/api/auth/check");
    if (res.ok) showApp();
    else {
      loginScreen.classList.remove("hidden");
      appScreen.classList.add("hidden");
    }
  } catch {
    loginScreen.classList.remove("hidden");
  }
}

loginForm.addEventListener("submit", async (e) => {
  e.preventDefault();
  loginError.textContent = "";
  const res = await fetch("/api/login", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ pin: pinInput.value }),
  });
  if (res.ok) {
    pinInput.value = "";
    showApp();
  } else {
    loginError.textContent = "Wrong PIN";
  }
});

document.getElementById("logout-btn").addEventListener("click", async () => {
  loggingOut = true;
  voiceSession = false;
  stopSpeaking();
  recognition?.abort();
  await fetch("/api/logout", { method: "POST" });
  if (ws) ws.close();
  location.reload();
});

document.getElementById("clear-btn").addEventListener("click", async () => {
  voiceSession = false;
  stopSpeaking();
  recognition?.abort();
  await fetch(`/api/clear?chat_id=${encodeURIComponent(currentChatId)}`, { method: "POST" });
  endLive("Cleared");
  chatColumn.innerHTML = "";
  showEmptyState();
});

async function showApp() {
  loginScreen.classList.add("hidden");
  appScreen.classList.remove("hidden");
  await Promise.all([refreshStatus(), loadChats(), loadHistory()]);
  connectWs();
  msgInput.focus();
}

async function refreshStatus() {
  try {
    const res = await fetch("/api/status");
    if (!res.ok) return;
    const data = await res.json();
    statusPill.textContent = data.online
      ? `Online · ${data.chat_model}`
      : "Ollama offline on your PC";
    statusPill.className = `status-text ${data.online ? "online" : "offline"}`;
    renderTrusted(!!data.trusted_full_access);
    renderSpeed(data.skydive_speed || "default");
    if (data.version) {
      currentVersion = data.version;
      modeMeta.textContent = `LOCAL GPU \u00B7 NO CLOUD \u00B7 v${data.version}`;
    }
    if (data.update_available && data.latest_version) {
      renderUpdate({ latest: data.latest_version, notes: pendingUpdate?.notes || "", release_url: pendingUpdate?.release_url || "" });
    }
    if (data.skydive_active) showSteerBar(true);
  } catch {
    statusPill.textContent = "Cannot reach your PC";
    statusPill.className = "status-text offline";
  }
}

async function loadChats() {
  try {
    const res = await fetch("/api/chats");
    if (!res.ok) return;
    const data = await res.json();
    const chats = data.chats || [];
    if (chats.length && !chats.some((c) => c.id === currentChatId)) {
      currentChatId = chats[0].id;
      localStorage.setItem("midori_chat_id", currentChatId);
    }
    chatsPanel.innerHTML = "";
    for (const c of chats) {
      const row = document.createElement("div");
      row.className = `chat-item${c.id === currentChatId ? " active" : ""}`;
      const title = document.createElement("span");
      title.className = "chat-item-title";
      title.textContent = c.title || "New chat";
      row.appendChild(title);
      row.addEventListener("click", () => switchChat(c.id));
      if (chats.length > 1) {
        const del = document.createElement("button");
        del.type = "button";
        del.className = "chat-del";
        del.textContent = "✕";
        del.title = "Delete chat";
        del.addEventListener("click", (e) => {
          e.stopPropagation();
          deleteChat(c.id);
        });
        row.appendChild(del);
      }
      chatsPanel.appendChild(row);
    }
  } catch {}
}

async function createNewChat() {
  const res = await fetch("/api/chats", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ title: "New chat" }),
  });
  if (!res.ok) return;
  const data = await res.json();
  if (data.chat) {
    currentChatId = data.chat.id;
    localStorage.setItem("midori_chat_id", currentChatId);
    chatsPanel.classList.add("hidden");
    chatsBtn.setAttribute("aria-expanded", "false");
    await Promise.all([loadChats(), loadHistory()]);
    msgInput.focus();
  }
}

async function switchChat(id) {
  if (id === currentChatId) {
    chatsPanel.classList.add("hidden");
    chatsBtn.setAttribute("aria-expanded", "false");
    return;
  }
  currentChatId = id;
  localStorage.setItem("midori_chat_id", currentChatId);
  chatsPanel.classList.add("hidden");
  chatsBtn.setAttribute("aria-expanded", "false");
  await Promise.all([loadChats(), loadHistory()]);
}

async function deleteChat(id) {
  await fetch(`/api/chats/${encodeURIComponent(id)}/delete`, { method: "POST" });
  if (id === currentChatId) {
    currentChatId = "default";
    localStorage.setItem("midori_chat_id", currentChatId);
  }
  await Promise.all([loadChats(), loadHistory()]);
}

chatsBtn.addEventListener("click", () => {
  const open = chatsPanel.classList.toggle("hidden") === false;
  chatsBtn.setAttribute("aria-expanded", String(open));
  if (open) loadChats();
});
newChatBtn.addEventListener("click", createNewChat);
stopBtn.addEventListener("click", () => {
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: "stop" }));
  }
});

async function loadHistory() {
  const res = await fetch(`/api/history?chat_id=${encodeURIComponent(currentChatId)}`);
  chatColumn.innerHTML = "";
  if (!res.ok) return showEmptyState();
  const data = await res.json();
  if (!data.messages.length) return showEmptyState();
  for (const m of data.messages) appendMessage(m.role, m.content, m.model, m.image_url);
  scrollToBottom(true);
}

function showEmptyState() {
  if (document.getElementById("empty-state")) return;
  const el = document.createElement("div");
  el.id = "empty-state";
  el.className = "empty-state";
  const hour = new Date().getHours();
  const greeting = hour < 5 ? "Still up, Umer?" : hour < 12 ? "Good morning, Umer" : hour < 17 ? "Good afternoon, Umer" : hour < 21 ? "Good evening, Umer" : "Good night, Umer";
  el.innerHTML = `
    <div class="avatar large">${LEAF_SVG}</div>
    <h2>${greeting}</h2>
    <p>I am Midori, running on your own GPU. Talk to me, send me a photo, or let me run your PC for you.</p>
    <div class="suggestions">
      <button class="chip" data-action="talk">Talk to Midori</button>
      <button class="chip" data-prompt="Check my PC and GPU stats">GPU &amp; PC stats</button>
      <button class="chip" data-prompt="What is on my PC screen right now?">What is on my screen?</button>
      <button class="chip" data-prompt="Use my PC: open the browser and search for today's biggest AI news">Use my PC for me</button>
      <button class="chip" data-prompt="Take a screenshot of my PC">Screenshot my PC</button>
      <button class="chip" data-prompt="List top running processes">Running apps</button>
      <button class="chip" data-prompt="Pause or play my music">Pause music</button>
      <button class="chip" data-prompt="What can you do?">What can you do?</button>
    </div>`;
  chatColumn.appendChild(el);
  for (const chip of el.querySelectorAll(".chip")) {
    chip.addEventListener("click", () => {
      if (chip.dataset.action === "talk") {
        voiceSession = true;
        startListening(false);
      } else sendPrompt(chip.dataset.prompt);
    });
  }
}

/* ---------- Trusted full-access mode ---------- */

function renderTrusted(enabled) {
  trustedFullAccess = enabled;
  trustedBtn.setAttribute("aria-pressed", String(enabled));
  trustedBtn.classList.toggle("on", enabled);
  trustedBtn.innerHTML = `<span class="tab-dot"></span>FULL ACCESS ${enabled ? "ON" : "OFF"}`;
  trustedBanner.classList.toggle("hidden", !enabled);
}

trustedBtn.addEventListener("click", async () => {
  const next = !trustedFullAccess;
  if (next && !confirm(
    "Turn on trusted full access?\n\nMidori will run terminal commands, write and delete files, open and kill apps, and use your mouse and keyboard WITHOUT asking first. Every action is still logged, and she still stops for passwords, payments and captchas.\n\nOnly keep this on while your PIN is private and Midori is reachable only on your Wi-Fi or Tailscale."
  )) return;
  const res = await fetch("/api/settings/trusted-full-access", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ enabled: next }),
  });
  if (!res.ok) {
    appendMessage("assistant", "Could not change trusted full-access mode. Check that Midori is still running on your PC.", "error", null);
    return;
  }
  const data = await res.json();
  renderTrusted(!!data.trusted_full_access);
  appendMessage(
    "assistant",
    data.trusted_full_access
      ? "Trusted full access is ON. I will run PC actions without approval taps and log every one. Tap FULL ACCESS ON to turn it off."
      : "Trusted full access is OFF. Risky PC actions will ask for your approval tap again.",
    "system",
    null
  );
});

/* ---------- Skydive clone: speed, steering, replay ---------- */

function renderSpeed(speed) {
  skydiveSpeed = speed === "fastest" ? "fastest" : "default";
  speedBtn.setAttribute("aria-pressed", String(skydiveSpeed === "fastest"));
  speedBtn.classList.toggle("on", skydiveSpeed === "fastest");
  speedBtn.innerHTML = `<span class="tab-dot"></span>SPEED ${skydiveSpeed.toUpperCase()}`;
}

speedBtn.addEventListener("click", async () => {
  const next = skydiveSpeed === "fastest" ? "default" : "fastest";
  const res = await fetch("/api/settings/skydive-speed", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ speed: next }),
  });
  if (!res.ok) {
    appendMessage("assistant", "Could not change Skydive speed. Check that Midori is still running on your PC.", "error", null);
    return;
  }
  const data = await res.json();
  renderSpeed(data.skydive_speed);
  appendMessage(
    "assistant",
    data.skydive_speed === "fastest"
      ? "Skydive speed is Fastest. Smaller frames, shorter pauses, no UI control list. Quicker, a little less careful."
      : "Skydive speed is Default. Bigger frames, UI control grounding, calmer pauses.",
    "system",
    null
  );
});

function showSteerBar(show) {
  steerBar.classList.toggle("hidden", !show);
}

function sendSteer() {
  const text = steerInput.value.trim();
  if (!text) return;
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: "skydive_steer", text }));
    steerInput.value = "";
  }
}

document.getElementById("steer-btn").addEventListener("click", sendSteer);
steerInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); sendSteer(); }
});
document.getElementById("steer-stop-btn").addEventListener("click", () => {
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: "skydive_stop" }));
  }
});

async function loadSessions() {
  sessionsPanel.innerHTML = "";
  const head = document.createElement("div");
  head.className = "sessions-head";
  head.textContent = "SKYDIVE SESSION REPLAY";
  sessionsPanel.appendChild(head);
  try {
    const res = await fetch("/api/skydive/sessions");
    if (!res.ok) throw new Error("bad status");
    const data = await res.json();
    const sessions = data.sessions || [];
    if (!sessions.length) {
      const empty = document.createElement("p");
      empty.className = "sessions-empty";
      empty.textContent = "No Skydive sessions yet. Ask Midori to use your PC and the replay will land here.";
      sessionsPanel.appendChild(empty);
      return;
    }
    for (const session of sessions) {
      const row = document.createElement("button");
      row.type = "button";
      row.className = "session-row";
      const when = session.created_at ? new Date(session.created_at).toLocaleString() : "";
      row.textContent = `${session.status.toUpperCase()} · ${session.speed} · ${when} · ${session.task}`;
      row.addEventListener("click", () => loadSessionSteps(session, row));
      sessionsPanel.appendChild(row);
    }
  } catch {
    const err = document.createElement("p");
    err.className = "sessions-empty";
    err.textContent = "Could not load sessions from your PC.";
    sessionsPanel.appendChild(err);
  }
}

async function loadSessionSteps(session, row) {
  let detail = row.nextElementSibling;
  if (detail && detail.classList.contains("session-steps")) {
    detail.classList.toggle("hidden");
    return;
  }
  detail = document.createElement("div");
  detail.className = "session-steps";
  detail.textContent = "Loading steps...";
  row.after(detail);
  try {
    const res = await fetch(`/api/skydive/sessions/${encodeURIComponent(session.id)}/steps`);
    if (!res.ok) throw new Error("bad status");
    const data = await res.json();
    detail.innerHTML = "";
    if (session.result) {
      const result = document.createElement("p");
      result.className = "session-result";
      result.textContent = session.result;
      detail.appendChild(result);
    }
    for (const step of data.steps || []) {
      const item = document.createElement("div");
      item.className = "session-step";
      if (step.screenshot_url) {
        const img = document.createElement("img");
        img.src = step.screenshot_url;
        img.alt = `Step ${step.step_index} screenshot`;
        img.loading = "lazy";
        item.appendChild(img);
      }
      const label = document.createElement("span");
      label.textContent = `${step.step_index}. ${step.action}${step.reason ? ` · ${step.reason}` : ""}`;
      item.appendChild(label);
      detail.appendChild(item);
    }
    if (!(data.steps || []).length) {
      detail.textContent = "No steps recorded for this session.";
    }
  } catch {
    detail.textContent = "Could not load steps for this session.";
  }
}

sessionsBtn.addEventListener("click", () => {
  const open = sessionsPanel.classList.toggle("hidden") === false;
  sessionsBtn.setAttribute("aria-expanded", String(open));
  if (open) loadSessions();
});

function removeEmptyState() {
  document.getElementById("empty-state")?.remove();
}


/* ---------- Auto-update ---------- */

function renderUpdate(info) {
  if (!info || !info.latest) return;
  pendingUpdate = info;
  updateBtn.classList.remove("hidden");
  updateBtn.innerHTML = `<span class="tab-dot"></span>UPDATE v${info.latest}`;
}

updateBtn.addEventListener("click", async () => {
  let info = pendingUpdate;
  try {
    const res = await fetch("/api/update/check");
    if (res.ok) {
      const data = await res.json();
      if (!data.update_available) {
        updateBtn.classList.add("hidden");
        appendMessage("assistant", `Midori ${data.current} is already the latest release.`, "system", null);
        return;
      }
      info = data;
      renderUpdate(data);
    }
  } catch { /* fall through with the last known info */ }
  const notes = (info?.notes || "").trim().slice(0, 600);
  if (!confirm(
    `Update Midori ${currentVersion ? "v" + currentVersion + " " : ""}to v${info.latest}?\n\n` +
    (notes ? notes + "\n\n" : "") +
    "She downloads the release, verifies its checksum, restarts herself, and keeps your .env and data untouched."
  )) return;
  updateBtn.disabled = true;
  updateBtn.innerHTML = `<span class="tab-dot"></span>UPDATING...`;
  try {
    const res = await fetch("/api/update/apply", { method: "POST" });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(data.error || "Update failed to start.");
    appendMessage("assistant", data.message || "Updating. Midori will restart in a few seconds.", "system", null);
    pollForRestart();
  } catch (err) {
    updateBtn.disabled = false;
    renderUpdate(info);
    appendMessage("assistant", `Update did not start: ${err.message}`, "error", null);
  }
});

function pollForRestart() {
  const started = Date.now();
  const timer = setInterval(async () => {
    if (Date.now() - started > 120000) {
      clearInterval(timer);
      appendMessage("assistant", "Still waiting for Midori to come back. Check the tray icon on your PC, or look at data/updates/update.log.", "error", null);
      return;
    }
    try {
      const res = await fetch("/api/status");
      if (!res.ok) return;
      const data = await res.json();
      if (data.version && data.version !== currentVersion) {
        clearInterval(timer);
        location.reload();
      }
    } catch { /* server is restarting, keep polling */ }
  }, 3000);
}

/* ---------- WebSocket ---------- */

function connectWs() {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/ws/chat`);

  ws.onmessage = (ev) => {
    let data;
    try { data = JSON.parse(ev.data); } catch { return; }

    if (data.type === "status") {
      ensureLive();
      addStep(data.text, data.stage);
      if (data.stage === "computer" || data.stage === "safety") showSteerBar(true);
    } else if (data.type === "thinking_delta") {
      ensureLive();
      appendThinking(data.text);
    } else if (data.type === "content_delta") {
      ensureLive();
      appendAnswerDelta(data.text);
    } else if (data.type === "message") {
      finishLiveMessage(data);
      loadChats();
      showSteerBar(false);
    } else if (data.type === "stopped") {
      endLive("Stopped");
    } else if (data.type === "trusted_full_access") {
      renderTrusted(!!data.enabled);
    } else if (data.type === "update_available") {
      renderUpdate(data);
      appendMessage("assistant", `Midori ${data.latest} is ready. Tap UPDATE when you want me to install it. Your settings and data stay untouched.`, "system", null);
    } else if (data.type === "skydive_speed") {
      renderSpeed(data.speed);
    } else if (data.type === "skydive_session") {
      if (data.state === "started") {
        showSteerBar(true);
        ensureLive();
        addStep(`Skydive session started (${data.speed}): ${data.task}`, "computer");
      } else if (data.state === "ended") {
        showSteerBar(false);
        addStep(`Skydive session ${data.status}`, "computer");
      }
    } else if (data.type === "reminder_due") {
      const msg = `**Reminder:** ${data.text}`;
      appendMessage("assistant", msg, "reminder", null);
      speak(`Reminder: ${data.text}`, { force: true });
    } else if (data.type === "approval_required") {
      endLive("Waiting for your approval");
      appendApprovalCard(data);
      speak(`Approval needed. ${data.summary}`);
    } else if (data.type === "security_agent") {
      renderSecRoster(data.agents || []);
    } else if (data.type === "security_plan") {
      showSecPlan(data.plan || "");
    } else if (data.type === "security_operation") {
      secCurrentOperation = data.operation_id;
      renderSecRoster(data.agents || []);
      showSecPlan(data.plan || "");
      showSecScore(data.score);
      showSecDiff(data.diff);
      renderSecFindings(data.findings || []);
      document.getElementById("sec-report").classList.remove("hidden");
      loadSecGraph(data.operation_id);
      loadSecHistory();
    } else if (data.type === "security_result") {
      endLive("Operation complete");
      appendMessage("assistant", data.result, "system", null);
      speakReply(data.status === "executed" ? "Operation complete. Findings are in the chat." : "Operation stopped. Details are in the chat.");
      const startBtn = document.getElementById("sec-start");
      if (startBtn) startBtn.disabled = false;
    } else if (data.type === "action_result") {
      showSteerBar(false);
      endLive("Done");
      appendMessage("assistant", data.result, "system", data.image_url || null);
      speakReply(data.result);
    } else if (data.type === "error") {
      showSteerBar(false);
      endLive("Stopped");
      appendMessage("assistant", data.text, "error", null);
      speakReply(data.text);
    }
  };

  ws.onclose = () => {
    if (loggingOut) return;
    statusPill.textContent = "Reconnecting...";
    statusPill.className = "status-text offline";
    setTimeout(() => { connectWs(); refreshStatus(); }, 2500);
  };
}

/* ---------- Live thinking turn (like Muse) ---------- */

function ensureLive() {
  if (!live) startLiveTurn();
  return live;
}

function startLiveTurn() {
  removeEmptyState();
  const root = document.createElement("div");
  root.className = "turn assistant-turn";
  root.innerHTML = `
    <div class="avatar">${LEAF_SVG}</div>
    <div class="turn-body">
      <div class="turn-name">Midori</div>
      <div class="thinking">
        <button type="button" class="thinking-head" aria-expanded="true">
          <span class="thinking-dot"></span>
          <span class="thinking-label shimmer">Midori is thinking</span>
          <span class="thinking-time">0.0s</span>
          <span class="thinking-chevron">▾</span>
        </button>
        <div class="thinking-body">
          <div class="steps"></div>
          <div class="thinking-text hidden"></div>
        </div>
      </div>
      <div class="answer hidden"></div>
      <div class="turn-meta hidden"></div>
    </div>`;
  chatColumn.appendChild(root);

  const head = root.querySelector(".thinking-head");
  const body = root.querySelector(".thinking-body");
  head.addEventListener("click", () => {
    const open = body.classList.toggle("collapsed") === false;
    head.setAttribute("aria-expanded", String(open));
    head.querySelector(".thinking-chevron").textContent = open ? "▾" : "▸";
  });

  live = {
    root,
    head,
    body,
    label: root.querySelector(".thinking-label"),
    time: root.querySelector(".thinking-time"),
    steps: root.querySelector(".steps"),
    thinkingText: root.querySelector(".thinking-text"),
    answer: root.querySelector(".answer"),
    meta: root.querySelector(".turn-meta"),
    thinkRaw: "",
    answerRaw: "",
    started: performance.now(),
    answerStarted: false,
    timer: null,
  };
  live.timer = setInterval(() => {
    if (live) live.time.textContent = `${((performance.now() - live.started) / 1000).toFixed(1)}s`;
  }, 100);
  sendBtn.classList.add("hidden");
  stopBtn.classList.remove("hidden");
  scrollToBottom();
  return live;
}

function addStep(text, stage) {
  if (!live || !text) return;
  for (const s of live.steps.querySelectorAll(".step.active")) {
    s.classList.remove("active");
    s.classList.add("done");
    s.querySelector(".step-icon").textContent = "✓";
  }
  const step = document.createElement("div");
  step.className = "step active";
  const icon = stage === "tool" ? "⚙" : stage === "coder" ? "⌘" : stage === "vision" ? "◉" : stage === "computer" ? "⌖" : stage === "security" ? "⬢" : "✦";
  step.innerHTML = `<span class="step-icon">${icon}</span><span></span>`;
  step.lastElementChild.textContent = text;
  live.steps.appendChild(step);
  if (!live.answerStarted) live.label.textContent = text;
  scrollToBottom();
}

function appendThinking(text) {
  if (!live || !text) return;
  live.thinkRaw += text;
  live.thinkingText.classList.remove("hidden");
  live.thinkingText.textContent = live.thinkRaw;
  live.thinkingText.scrollTop = live.thinkingText.scrollHeight;
  scrollToBottom();
}

function appendAnswerDelta(text) {
  if (!live || !text) return;
  if (!live.answerStarted) {
    live.answerStarted = true;
    const secs = ((performance.now() - live.started) / 1000).toFixed(1);
    live.label.textContent = live.thinkRaw ? `Thought for ${secs}s` : "Midori";
    live.label.classList.remove("shimmer");
    live.head.querySelector(".thinking-dot").classList.add("done");
    live.body.classList.add("collapsed");
    live.head.setAttribute("aria-expanded", "false");
    live.head.querySelector(".thinking-chevron").textContent = "▸";
    live.answer.classList.remove("hidden");
  }
  live.answerRaw += text;
  live.answer.innerHTML = renderMarkdown(live.answerRaw) + `<span class="cursor"></span>`;
  scrollToBottom();
}

function finishLiveMessage(data) {
  if (!live) {
    appendMessage(data.role, data.content, data.model, data.image_url);
    speakReply(data.content);
    return;
  }
  const turn = live;
  const secs = ((performance.now() - turn.started) / 1000).toFixed(1);
  clearInterval(turn.timer);
  turn.time.textContent = `${secs}s`;
  turn.label.textContent = turn.thinkRaw ? `Thought for ${secs}s` : "Midori";
  turn.label.classList.remove("shimmer");
  turn.head.querySelector(".thinking-dot").classList.add("done");
  for (const s of turn.steps.querySelectorAll(".step.active")) {
    s.classList.remove("active");
    s.classList.add("done");
    s.querySelector(".step-icon").textContent = "✓";
  }
  if (!turn.thinkRaw && !turn.steps.children.length) {
    turn.root.querySelector(".thinking").remove();
  } else {
    turn.body.classList.add("collapsed");
    turn.head.querySelector(".thinking-chevron").textContent = "▸";
  }

  turn.answer.classList.remove("hidden");
  turn.answer.innerHTML = renderMarkdown(data.content || turn.answerRaw || "");
  if (data.image_url) turn.answer.appendChild(makeImage(data.image_url));
  addMeta(turn.meta, data.model, data.content || turn.answerRaw);
  live = null;
  stopBtn.classList.add("hidden");
  sendBtn.classList.remove("hidden");
  scrollToBottom();
  speakReply(data.content || turn.answerRaw);
}

function endLive(label) {
  if (!live) return;
  clearInterval(live.timer);
  live.label.textContent = label;
  live.label.classList.remove("shimmer");
  live.head.querySelector(".thinking-dot").classList.add("done");
  if (!live.answerRaw) live.answer.remove();
  live = null;
  stopBtn.classList.add("hidden");
  sendBtn.classList.remove("hidden");
}

/* ---------- Messages ---------- */

function appendMessage(role, content, model, imageUrl) {
  removeEmptyState();
  if (role === "user") {
    const div = document.createElement("div");
    div.className = "turn user-turn";
    const bubble = document.createElement("div");
    bubble.className = "user-bubble";
    bubble.textContent = content || "";
    if (imageUrl) bubble.appendChild(makeImage(imageUrl));
    div.appendChild(bubble);
    chatColumn.appendChild(div);
  } else {
    const root = document.createElement("div");
    root.className = "turn assistant-turn";
    root.innerHTML = `
      <div class="avatar">${LEAF_SVG}</div>
      <div class="turn-body">
        <div class="turn-name">Midori</div>
        <div class="answer"></div>
        <div class="turn-meta hidden"></div>
      </div>`;
    const answer = root.querySelector(".answer");
    answer.innerHTML = renderMarkdown(content || "");
    if (imageUrl) answer.appendChild(makeImage(imageUrl));
    addMeta(root.querySelector(".turn-meta"), model, content);
    chatColumn.appendChild(root);
  }
  scrollToBottom();
}

function makeImage(url) {
  const img = document.createElement("img");
  img.src = url;
  img.alt = "Image";
  img.className = "msg-img";
  img.onclick = () => window.open(url, "_blank");
  return img;
}

function addMeta(meta, model, text) {
  if (!model && !text) return;
  meta.classList.remove("hidden");
  meta.innerHTML = "";
  if (model) {
    const span = document.createElement("span");
    span.textContent = model;
    meta.appendChild(span);
  }
  if (text) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "copy-btn";
    btn.textContent = "Copy";
    btn.onclick = async () => {
      try {
        await navigator.clipboard.writeText(text);
        btn.textContent = "Copied";
        setTimeout(() => (btn.textContent = "Copy"), 1500);
      } catch { btn.textContent = "Copy failed"; }
    };
    meta.appendChild(btn);
    const listenBtn = document.createElement("button");
    listenBtn.type = "button";
    listenBtn.className = "copy-btn";
    listenBtn.textContent = "Listen";
    listenBtn.onclick = () => speak(text, { force: true });
    meta.appendChild(listenBtn);
    const regenBtn = document.createElement("button");
    regenBtn.type = "button";
    regenBtn.className = "copy-btn";
    regenBtn.textContent = "Regenerate";
    regenBtn.onclick = () => {
      if (!ws || ws.readyState !== WebSocket.OPEN) return;
      stopSpeaking();
      const turns = chatColumn.querySelectorAll(".assistant-turn");
      const lastTurn = turns[turns.length - 1];
      if (lastTurn) lastTurn.remove();
      startLiveTurn();
      addStep("Regenerating reply", "thinking");
      ws.send(JSON.stringify({ type: "regenerate", chat_id: currentChatId }));
    };
    meta.appendChild(regenBtn);
  }
}

function appendApprovalCard(data) {
  removeEmptyState();
  const card = document.createElement("div");
  card.className = "approval-card";
  card.innerHTML = `
    <div class="approval-title">Approval needed</div>
    <div class="approval-tool"></div>
    <div class="approval-summary"></div>
    <div class="approval-actions">
      <button class="btn-approve">Approve</button>
      <button class="btn-deny">Deny</button>
    </div>`;
  card.querySelector(".approval-tool").textContent = data.tool_name;
  card.querySelector(".approval-summary").textContent = data.summary;

  const approveBtn = card.querySelector(".btn-approve");
  const denyBtn = card.querySelector(".btn-deny");
  const sendDecision = (approved) => {
    approveBtn.disabled = true;
    denyBtn.disabled = true;
    card.classList.add(approved ? "approved" : "denied");
    ws.send(JSON.stringify({ type: "approval", action_id: data.action_id, approved }));
    if (approved) {
      startLiveTurn();
      addStep("Running the approved action", "tool");
    }
  };
  approveBtn.onclick = () => sendDecision(true);
  denyBtn.onclick = () => sendDecision(false);
  chatColumn.appendChild(card);
  scrollToBottom();
}

/* ---------- Safe mini-markdown ---------- */

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, (c) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  }[c]));
}

function renderMarkdown(text) {
  const parts = String(text).split(/```(\w*)\n?([\s\S]*?)(?:```|$)/g);
  let html = "";
  for (let i = 0; i < parts.length; i++) {
    if (i % 3 === 0) html += renderInlineBlocks(parts[i]);
    else if (i % 3 === 2) {
      html += `<pre class="code-block"><code>${escapeHtml(parts[i].replace(/\n$/, ""))}</code></pre>`;
    }
  }
  return html;
}

function renderInlineBlocks(text) {
  return text.split(/\n{2,}/).map((block) => {
    const lines = block.split("\n").filter((l) => l.trim() !== "");
    if (!lines.length) return "";
    if (lines.every((l) => /^\s*[-*]\s+/.test(l))) {
      return "<ul>" + lines.map((l) => `<li>${inline(l.replace(/^\s*[-*]\s+/, ""))}</li>`).join("") + "</ul>";
    }
    if (lines.every((l) => /^\s*\d+[.)]\s+/.test(l))) {
      return "<ol>" + lines.map((l) => `<li>${inline(l.replace(/^\s*\d+[.)]\s+/, ""))}</li>`).join("") + "</ol>";
    }
    const heading = block.match(/^#{1,3}\s+(.*)$/m);
    if (heading && lines.length === 1) return `<h3>${inline(heading[1])}</h3>`;
    return `<p>${lines.map(inline).join("<br>")}</p>`;
  }).join("");
}

function inline(s) {
  return escapeHtml(s)
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/(^|\W)\*([^*\n]+)\*/g, "$1<em>$2</em>");
}

/* ---------- Voice talk ---------- */
/* Mic in: browser speech recognition. Voice out: browser speech synthesis.
   No extra downloads, and the abliterated chat model is untouched.
   Browsers only allow the mic in a secure context (HTTPS or localhost),
   so on a phone over plain LAN http the mic may be blocked. See README. */

const SpeechRecognitionCtor = window.SpeechRecognition || window.webkitSpeechRecognition;
let voiceReplies = localStorage.getItem("midori-voice-replies") !== "off";
let recognition = null;
let listening = false;
let voiceSession = false; // true while a hands-free voice conversation is open
let heardFinal = "";
let cancelListen = false;
let chosenVoice = null;

function updateVoiceBtn() {
  voiceBtn.textContent = voiceReplies ? "Voice on" : "Voice off";
  voiceBtn.classList.toggle("active", voiceReplies);
  voiceBtn.setAttribute("aria-pressed", String(voiceReplies));
}

voiceBtn.addEventListener("click", () => {
  voiceReplies = !voiceReplies;
  localStorage.setItem("midori-voice-replies", voiceReplies ? "on" : "off");
  updateVoiceBtn();
  if (voiceReplies) speak("Hi Umer, voice is on.", { force: true });
  else { voiceSession = false; stopSpeaking(); }
});

function pickVoice() {
  if (!("speechSynthesis" in window)) return null;
  const voices = speechSynthesis.getVoices();
  if (!voices.length) return null;
  const preferred = ["aria", "jenny", "zira", "samantha", "google uk english female", "female", "zira"];
  chosenVoice =
    voices.find((v) => v.lang.toLowerCase().startsWith("en") &&
      preferred.some((name) => v.name.toLowerCase().includes(name))) ||
    voices.find((v) => v.lang.toLowerCase() === "en-us") ||
    voices.find((v) => v.lang.toLowerCase().startsWith("en")) ||
    voices[0];
  return chosenVoice;
}
if ("speechSynthesis" in window) {
  pickVoice();
  speechSynthesis.onvoiceschanged = pickVoice;
}

function speakableText(text) {
  let clean = String(text || "")
    .replace(/```[\s\S]*?(?:```|$)/g, " Code block omitted. ")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/https?:\/\/\S+/g, "")
    .replace(/[*_#>`|]/g, "")
    .replace(/\p{Extended_Pictographic}/gu, "")
    .replace(/\s+/g, " ")
    .trim();
  if (clean.length > 1200) clean = clean.slice(0, 1200) + ". The rest is in the chat.";
  return clean;
}

function stopSpeaking() {
  if ("speechSynthesis" in window) speechSynthesis.cancel();
}

function speak(text, { force = false, onDone = null } = {}) {
  const clean = speakableText(text);
  if (!clean || (!voiceReplies && !force) || !("speechSynthesis" in window)) {
    if (onDone) onDone();
    return;
  }
  stopSpeaking();
  const chunks = clean.match(/[^.!?]+[.!?]+|\S[^.!?]*$/g) || [clean];
  const pieces = [];
  for (const chunk of chunks) {
    let rest = chunk.trim();
    while (rest.length > 180) {
      const cut = rest.lastIndexOf(" ", 180);
      pieces.push(rest.slice(0, cut > 60 ? cut : 180));
      rest = rest.slice(cut > 60 ? cut + 1 : 180);
    }
    if (rest) pieces.push(rest);
  }
  let index = 0;
  const keepAlive = setInterval(() => {
    if (speechSynthesis.speaking) speechSynthesis.resume();
    else clearInterval(keepAlive);
  }, 10000);
  const next = () => {
    if (index >= pieces.length) {
      clearInterval(keepAlive);
      if (onDone) onDone();
      return;
    }
    const utter = new SpeechSynthesisUtterance(pieces[index++]);
    utter.voice = chosenVoice || pickVoice();
    utter.lang = utter.voice?.lang || "en-US";
    utter.rate = 1.02;
    utter.pitch = 1.05;
    utter.onend = next;
    utter.onerror = next;
    speechSynthesis.speak(utter);
  };
  next();
}

/* Speak a reply, then reopen the mic if this is a hands-free conversation. */
function speakReply(text) {
  const reopen = () => {
    if (voiceSession && !live && !listening && document.visibilityState === "visible") {
      setTimeout(() => startListening(true), 400);
    }
  };
  if (voiceReplies) speak(text, { onDone: reopen });
  else reopen();
}

function setListeningUi(on) {
  listening = on;
  micBtn.classList.toggle("listening", on);
  micBtn.setAttribute("aria-pressed", String(on));
  micBtn.setAttribute("aria-label", on ? "Stop listening and send" : "Talk to Midori");
  composerHint.textContent = on
    ? "Listening... speak now. Tap the mic to send."
    : DEFAULT_HINT;
  msgInput.placeholder = on ? "Listening..." : "Message Midori...";
}

function startListening(auto = false) {
  if (listening) return;
  // Warm the vision model while the owner is still speaking, so the
  // first Skydive look is not a cold GPU start.
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ type: "prewarm" }));
  }
  if (!SpeechRecognitionCtor) {
    voiceSession = false;
    appendMessage("assistant",
      "This browser cannot hear you. Voice input needs Chrome or Edge. You can still type, and I can still speak my replies.",
      "system", null);
    return;
  }
  stopSpeaking();
  heardFinal = "";
  cancelListen = false;
  recognition = new SpeechRecognitionCtor();
  recognition.lang = "en-US";
  recognition.interimResults = true;
  recognition.continuous = false;
  recognition.maxAlternatives = 1;

  recognition.onresult = (event) => {
    let interim = "";
    for (const result of event.results) {
      if (result.isFinal) heardFinal += result[0].transcript;
      else interim += result[0].transcript;
    }
    msgInput.value = (heardFinal + interim).trim();
    syncComposer();
  };
  recognition.onerror = (event) => {
    if (event.error === "no-speech" || event.error === "aborted") {
      if (auto) voiceSession = false;
      return;
    }
    voiceSession = false;
    const secureHint = window.isSecureContext
      ? "Check the microphone permission for this page, then tap the mic again."
      : "Browsers block the mic on plain http pages. Open me through Tailscale HTTPS, on localhost, or allow this address in Chrome flags. See the README voice section.";
    appendMessage("assistant", `I could not hear you (${event.error}). ${secureHint}`, "system", null);
  };
  recognition.onend = () => {
    setListeningUi(false);
    const heard = (heardFinal || msgInput.value).trim();
    msgInput.value = "";
    syncComposer();
    if (!cancelListen && heard) sendPrompt(heard, true);
    else if (!heard) voiceSession = false;
  };
  try {
    recognition.start();
    setListeningUi(true);
  } catch {
    setListeningUi(false);
  }
}

micBtn.addEventListener("click", () => {
  if (listening) {
    heardFinal = msgInput.value.trim();
    if (!heardFinal) { cancelListen = true; voiceSession = false; }
    recognition?.stop();
  } else {
    voiceSession = true;
    startListening(false);
  }
});

updateVoiceBtn();

/* ---------- Composer ---------- */

function nearBottom() {
  return chatLog.scrollHeight - chatLog.scrollTop - chatLog.clientHeight < 160;
}
function scrollToBottom(force = false) {
  if (force || nearBottom()) chatLog.scrollTop = chatLog.scrollHeight;
}

function sendPrompt(text, fromVoice = false) {
  const trimmed = text.trim();
  if (!trimmed && !pendingPhoto) return;
  if (!fromVoice) voiceSession = false;
  stopSpeaking();
  if (!ws || ws.readyState !== WebSocket.OPEN) {
    appendMessage("assistant", "Still connecting to your PC. Try again in a second.", "system", null);
    return;
  }
  const photo = pendingPhoto;
  clearPendingPhoto();
  appendMessage("user", trimmed || "What is in this photo?", null, photo ? photo.dataUrl : null);
  startLiveTurn();
  addStep(photo ? "Looking at your photo" : "Midori is thinking", photo ? "vision" : "thinking");
  ws.send(JSON.stringify({ type: "chat", chat_id: currentChatId, text: trimmed, image: photo ? photo.b64 : null }));
}

/* ---------- Photo sending (her eyes) ---------- */

function clearPendingPhoto() {
  pendingPhoto = null;
  photoPreview.classList.add("hidden");
  photoPreviewImg.removeAttribute("src");
  photoInput.value = "";
  syncComposer();
}

photoBtn.addEventListener("click", () => photoInput.click());
document.getElementById("photo-remove").addEventListener("click", clearPendingPhoto);

photoInput.addEventListener("change", () => {
  const file = photoInput.files && photoInput.files[0];
  if (!file) return;
  const url = URL.createObjectURL(file);
  const img = new Image();
  img.onload = () => {
    URL.revokeObjectURL(url);
    // Shrink to max 1280px so the vision model stays fast on the GPU.
    const scale = Math.min(1, 1280 / Math.max(img.width, img.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(img.width * scale));
    canvas.height = Math.max(1, Math.round(img.height * scale));
    canvas.getContext("2d").drawImage(img, 0, 0, canvas.width, canvas.height);
    const dataUrl = canvas.toDataURL("image/jpeg", 0.85);
    pendingPhoto = { b64: dataUrl.split(",")[1], dataUrl };
    photoPreviewImg.src = dataUrl;
    photoPreview.classList.remove("hidden");
    syncComposer();
    msgInput.focus();
  };
  img.onerror = () => {
    URL.revokeObjectURL(url);
    appendMessage("assistant", "I could not read that photo. Try another one.", "system", null);
  };
  img.src = url;
});

function syncComposer() {
  sendBtn.disabled = !msgInput.value.trim() && !pendingPhoto;
  msgInput.style.height = "auto";
  msgInput.style.height = Math.min(msgInput.scrollHeight, 140) + "px";
}

chatForm.addEventListener("submit", (e) => {
  e.preventDefault();
  sendPrompt(msgInput.value);
  msgInput.value = "";
  syncComposer();
});

msgInput.addEventListener("input", syncComposer);
msgInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    chatForm.requestSubmit();
  }
});

syncComposer();
init();

/* ---------- Decepticon console: modes and security operation ---------- */
const tabChat = document.getElementById("tab-chat");
const tabSecurity = document.getElementById("tab-security");
const securityPanel = document.getElementById("security-panel");
const secTarget = document.getElementById("sec-target");
const secObjective = document.getElementById("sec-objective");
const secAuthorized = document.getElementById("sec-authorized");
const secStart = document.getElementById("sec-start");
const SEC_AGENTS = ["Orchestrator","Planner","Recon","DNS","Subdomain","Port","TLS","Web","Crawler","API Surface","Exposure","Headers","Email Security","Analyst","Blue Team","Reporter"];
let secMode = "red";
let secCurrentOperation = null;
let secSandboxTrusted = false;

function renderSecRoster(agents) {
  const roster = document.getElementById("sec-roster");
  const byName = {};
  (agents || []).forEach((a) => { byName[a.name] = a; });
  roster.innerHTML = SEC_AGENTS.map((name) => {
    const a = byName[name] || { status: "idle", findings: 0, detail: "" };
    return `<div class="sec-agent ${escapeHtml(a.status)}" title="${escapeHtml(a.detail || "")}">
      <span class="sec-agent-dot"></span>
      <span class="sec-agent-name">${escapeHtml(name)}</span>
      <span class="sec-agent-state">${escapeHtml(a.status)}${a.findings ? ` · ${a.findings}` : ""}</span>
    </div>`;
  }).join("");
}
renderSecRoster([]);

function showSecPlan(plan) {
  if (!plan) return;
  document.getElementById("sec-plan").textContent = plan;
  document.getElementById("sec-plan-wrap").classList.remove("hidden");
}

function showSecScore(score) {
  const el = document.getElementById("sec-score");
  if (score === undefined || score === null) return;
  el.textContent = `SCORE ${score}/100`;
  el.className = "sec-score " + (score >= 85 ? "good" : score >= 65 ? "warn" : "bad");
}

function showSecDiff(diff) {
  const el = document.getElementById("sec-diff");
  if (!diff) return;
  const n = (diff.new_keys || []).length;
  const f = (diff.fixed_keys || []).length;
  const s = (diff.still_present_keys || []).length;
  if (!n && !f && !s) {
    el.textContent = "Retest diff: no previous operation on this target.";
  } else {
    el.innerHTML =
      `<span class="sec-diff-badge new">${n} new</span>` +
      `<span class="sec-diff-badge fixed">${f} fixed</span>` +
      `<span class="sec-diff-badge still">${s} still present</span>`;
  }
  el.classList.remove("hidden");
}

function renderSecFindings(findings) {
  const wrap = document.getElementById("sec-findings-wrap");
  const el = document.getElementById("sec-findings");
  if (!findings.length) {
    el.innerHTML = `<p class="sec-empty">No findings. Clean surface.</p>`;
  } else {
    el.innerHTML = findings.map((f) => `
      <div class="sec-finding ${escapeHtml(String(f.severity).toLowerCase())}">
        <div class="sec-finding-head"><span class="sec-sev">${escapeHtml(f.severity)}</span>
        <strong>${escapeHtml(f.title)}</strong><span class="sec-finding-agent">${escapeHtml(f.agent)}</span></div>
        <p>${escapeHtml(f.evidence)}</p>
        <p class="sec-remediation">${escapeHtml(f.remediation)}</p>
      </div>`).join("");
  }
  wrap.classList.remove("hidden");
}

async function loadSecGraph(operationId) {
  try {
    const res = await fetch(`/api/security/operations/${encodeURIComponent(operationId)}/graph`);
    const data = await res.json();
    if (!data.ok) return;
    const entities = data.entities || [];
    const relations = data.relations || [];
    const groups = {};
    entities.forEach((e) => { (groups[e.kind] = groups[e.kind] || []).push(e); });
    document.getElementById("sec-graph").innerHTML =
      Object.keys(groups).sort().map((kind) => `
        <div class="sec-graph-group"><span class="sec-graph-kind">${escapeHtml(kind)} (${groups[kind].length})</span>
        ${groups[kind].slice(0, 30).map((e) => `<span class="sec-entity" title="${escapeHtml(e.detail || "")}">${escapeHtml(e.value)}</span>`).join("")}
        </div>`).join("") +
      `<p class="sec-empty">${relations.length} relations. Hover an entity for detail.</p>`;
    // Simple SVG node layout: host in the center, up to 24 entities around it.
    const nodes = entities.filter((e) => e.kind !== "host").slice(0, 24);
    const cx = 260, cy = 150;
    const host = entities.find((e) => e.kind === "host");
    let svg = `<svg viewBox="0 0 520 300" role="img" aria-label="Knowledge graph">`;
    nodes.forEach((e, i) => {
      const angle = (i / Math.max(nodes.length, 1)) * Math.PI * 2;
      const x = cx + Math.cos(angle) * 205;
      const y = cy + Math.sin(angle) * 112;
      svg += `<line x1="${cx}" y1="${cy}" x2="${x}" y2="${y}" class="sec-edge"/>`;
      svg += `<circle cx="${x}" cy="${y}" r="5" class="sec-node ${escapeHtml(e.kind)}"><title>${escapeHtml(e.kind)}: ${escapeHtml(e.value)}</title></circle>`;
      svg += `<text x="${x}" y="${y - 9}" class="sec-node-label">${escapeHtml(String(e.value).slice(0, 22))}</text>`;
    });
    svg += `<circle cx="${cx}" cy="${cy}" r="9" class="sec-node host"/>`;
    svg += `<text x="${cx}" y="${cy - 14}" class="sec-node-label host">${escapeHtml(host ? host.value : "host")}</text>`;
    svg += `</svg>`;
    document.getElementById("sec-graph-svg").innerHTML = svg;
    document.getElementById("sec-graph-wrap").classList.remove("hidden");
  } catch { /* graph is best effort */ }
}

async function openSecOperation(id) {
  try {
    const res = await fetch(`/api/security/operations/${encodeURIComponent(id)}`);
    const data = await res.json();
    if (!data.ok) return;
    const op = data.operation;
    secCurrentOperation = op.id;
    secTarget.value = op.host;
    secObjective.value = op.objective || "";
    setSecMode(op.mode === "blue" ? "blue" : "red");
    showSecPlan(op.plan);
    showSecScore(op.score);
    try { showSecDiff(JSON.parse(op.diff_json || "{}")); } catch { /* ignore */ }
    renderSecFindings(data.findings || []);
    document.getElementById("sec-report").classList.remove("hidden");
    loadSecGraph(op.id);
    updateSecStart();
  } catch { /* ignore */ }
}

async function loadSecHistory() {
  const el = document.getElementById("sec-history");
  try {
    const res = await fetch("/api/security/operations");
    const data = await res.json();
    if (!data.ok || !data.operations.length) {
      el.textContent = "No operations yet. Run one above.";
      return;
    }
    el.innerHTML = data.operations.map((op) => {
      const d = op.diff || {};
      const badges = [
        (d.new_keys || []).length ? `<span class="sec-diff-badge new">${d.new_keys.length} new</span>` : "",
        (d.fixed_keys || []).length ? `<span class="sec-diff-badge fixed">${d.fixed_keys.length} fixed</span>` : "",
      ].join("");
      return `<button type="button" class="sec-history-item" data-op="${escapeHtml(op.id)}">
        <span class="sec-history-host">${escapeHtml(op.host)}</span>
        <span class="sec-history-meta">${escapeHtml(op.mode)} · score ${op.score}/100 · ${escapeHtml(String(op.created_at).slice(0, 16).replace("T", " "))}</span>
        ${badges}
      </button>`;
    }).join("");
    el.querySelectorAll("[data-op]").forEach((btn) => {
      btn.addEventListener("click", () => openSecOperation(btn.dataset.op));
    });
  } catch {
    el.textContent = "History unavailable.";
  }
}

async function loadSecSandbox() {
  const el = document.getElementById("sec-sandbox");
  try {
    const res = await fetch("/api/security/sandbox");
    const data = await res.json();
    if (!data.ok) { el.textContent = "Sandbox status unavailable."; return; }
    secSandboxTrusted = !!data.trusted_full_access;
    el.innerHTML = data.tools.map((t) => `
      <div class="sec-tool ${t.available ? "available" : "missing"}">
        <span class="sec-tool-name">${escapeHtml(t.name)}</span>
        <span class="sec-tool-state">${t.available ? "installed" : "not installed"}</span>
        <span class="sec-tool-desc">${escapeHtml(t.description)}${t.available ? "" : ` Hint: ${escapeHtml(t.install_hint)}`}</span>
        ${t.runnable ? `<button type="button" class="sec-action-btn" data-tool="${escapeHtml(t.name)}" ${t.available ? "" : "disabled"}>Run ${escapeHtml(t.name)}</button>` : ""}
      </div>`).join("") + `<div id="sec-sandbox-output"></div>`;
    el.querySelectorAll("[data-tool]").forEach((btn) => {
      btn.addEventListener("click", () => runSecSandbox(btn.dataset.tool));
    });
  } catch {
    el.textContent = "Sandbox status unavailable.";
  }
}

async function runSecSandbox(tool) {
  const target = secTarget.value.trim();
  if (!target || !secAuthorized.checked) {
    appendMessage("assistant", "Sandbox tools need a target host and the authorization checkbox first.", "system", null);
    return;
  }
  if (!secSandboxTrusted && !window.confirm(`Run allowlisted ${tool} against ${target}? Read-only recon, scope-locked to this host.`)) {
    return;
  }
  const out = document.getElementById("sec-sandbox-output");
  if (out) out.textContent = `Running ${tool}...`;
  try {
    const res = await fetch("/api/security/sandbox/run", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        tool,
        target,
        operation_id: secCurrentOperation || "",
        authorized: true,
        approved: true,
      }),
    });
    const data = await res.json();
    if (out) {
      out.innerHTML = data.ok
        ? `<pre class="sec-pre">${escapeHtml(data.output)}</pre>`
        : `<p class="sec-empty">${escapeHtml(data.error || "Sandbox run failed.")}</p>`;
    }
  } catch (e) {
    if (out) out.textContent = `Sandbox run failed: ${e}`;
  }
}

function setSecMode(mode) {
  secMode = mode;
  document.getElementById("sec-mode-red").classList.toggle("active", mode === "red");
  document.getElementById("sec-mode-blue").classList.toggle("active", mode === "blue");
  document.getElementById("sec-mode-red").setAttribute("aria-pressed", String(mode === "red"));
  document.getElementById("sec-mode-blue").setAttribute("aria-pressed", String(mode === "blue"));
  document.body.classList.toggle("blue-team", mode === "blue");
}
document.getElementById("sec-mode-red").addEventListener("click", () => setSecMode("red"));
document.getElementById("sec-mode-blue").addEventListener("click", () => setSecMode("blue"));
document.getElementById("sec-history-refresh").addEventListener("click", loadSecHistory);
document.getElementById("sec-report").addEventListener("click", () => {
  if (secCurrentOperation) {
    window.open(`/api/security/operations/${encodeURIComponent(secCurrentOperation)}/report.md`, "_blank");
  }
});

function setMode(security) {
  document.body.classList.toggle("security-mode", security);
  securityPanel.classList.toggle("hidden", !security);
  tabChat.classList.toggle("active", !security);
  tabSecurity.classList.toggle("active", security);
  tabChat.setAttribute("aria-pressed", String(!security));
  tabSecurity.setAttribute("aria-pressed", String(security));
  if (security) {
    secTarget.focus();
    loadSecHistory();
    loadSecSandbox();
  }
}
tabChat.addEventListener("click", () => setMode(false));
tabSecurity.addEventListener("click", () => setMode(true));

function updateSecStart() {
  secStart.disabled = !(secTarget.value.trim() && secAuthorized.checked);
}
secTarget.addEventListener("input", updateSecStart);
secAuthorized.addEventListener("change", updateSecStart);

secStart.addEventListener("click", () => {
  const target = secTarget.value.trim();
  if (!target || !secAuthorized.checked) return;
  if (!ws || ws.readyState !== WebSocket.OPEN) {
    appendMessage("assistant", "Not connected to your PC yet. Give it a second and try again.", "system", null);
    return;
  }
  removeEmptyState();
  appendUser(`Security operation (${secMode}): ${target}`, null);
  startLive();
  addStep("security", `Operation started: ${target}`);
  renderSecRoster([]);
  secStart.disabled = true;
  ws.send(JSON.stringify({
    type: "security_scan",
    chat_id: currentChatId,
    target,
    objective: secObjective.value.trim(),
    mode: secMode,
    authorized: true,
  }));
  scrollToBottom();
});

/* ---------- Nexus-style shell: views, home, models, settings, welcome ---------- */
const VIEWS = ["home", "chat", "security", "models", "settings"];
let currentView = "chat";
let homeChats = [];
let homeFilter = "all";
let shellStatus = null;

function showView(name) {
  if (!VIEWS.includes(name)) name = "chat";
  currentView = name;
  for (const v of VIEWS) document.getElementById(`view-${v}`).classList.toggle("hidden", v !== name);
  document.querySelectorAll(".nav-item").forEach((b) => b.classList.toggle("active", b.dataset.view === name));
  document.getElementById("view-title").textContent = name[0].toUpperCase() + name.slice(1);
  if (name === "security") setMode(true);
  if (name === "chat") { setMode(false); scrollToBottom(true); }
  if (name === "home") renderHome();
  if (name === "models") renderModels();
  if (name === "settings") renderSettings();
}
document.querySelectorAll(".nav-item").forEach((b) => b.addEventListener("click", () => showView(b.dataset.view)));
tabChat.addEventListener("click", () => showView("chat"));
tabSecurity.addEventListener("click", () => showView("security"));
document.getElementById("collapse-btn").addEventListener("click", () => {
  const sb = document.getElementById("sidebar");
  sb.classList.toggle("collapsed");
  localStorage.setItem("midori_sidebar", sb.classList.contains("collapsed") ? "1" : "0");
});
if (localStorage.getItem("midori_sidebar") === "1") document.getElementById("sidebar").classList.add("collapsed");

function applyTheme(dark) {
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  localStorage.setItem("midori_theme", dark ? "dark" : "light");
  document.getElementById("theme-btn").setAttribute("aria-pressed", String(dark));
  document.querySelector('meta[name="theme-color"]').setAttribute("content", dark ? "#101613" : "#f4f8f4");
}
applyTheme(localStorage.getItem("midori_theme") === "dark");
const toggleTheme = () => applyTheme(document.documentElement.dataset.theme !== "dark");
document.getElementById("theme-btn").addEventListener("click", toggleTheme);
document.getElementById("settings-theme-btn").addEventListener("click", toggleTheme);

function fmtWhen(iso) {
  const d = new Date(iso); if (isNaN(d)) return "";
  const days = Math.floor((Date.now() - d) / 86400000);
  if (days <= 0) return "Today";
  if (days === 1) return "Yesterday";
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}
function chatCategory(title) {
  const t = (title || "").toLowerCase();
  if (/(code|python|typescript|javascript|rust|bug|api|sql|function|debug|react|next)/.test(t)) return "code";
  if (/(write|essay|email|letter|story|poem|draft|resume|cv)/.test(t)) return "writing";
  if (/(analy|data|report|compare|research|plan|review)/.test(t)) return "analysis";
  return "all";
}
function homeRow(c) {
  const row = document.createElement("div");
  row.className = `home-chat${c.id === currentChatId ? " active" : ""}`;
  const main = document.createElement("button");
  main.type = "button"; main.className = "home-chat-main";
  const title = document.createElement("strong"); title.textContent = c.title || "New chat";
  const meta = document.createElement("small");
  meta.textContent = `${fmtWhen(c.updated_at)} · ${c.message_count || 0} messages${shellStatus ? " · " + shellStatus.chat_model : ""}`;
  main.append(title, meta);
  main.addEventListener("click", async () => { await switchChat(c.id); showView("chat"); });
  const pin = document.createElement("button");
  pin.type = "button"; pin.className = `pin-btn${c.pinned ? " pinned" : ""}`;
  pin.innerHTML = '<span class="ms">push_pin</span>';
  pin.title = c.pinned ? "Unpin chat" : "Pin chat";
  pin.setAttribute("aria-label", pin.title);
  pin.addEventListener("click", async () => {
    await fetch(`/api/chats/${encodeURIComponent(c.id)}/pin`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pinned: !c.pinned }) });
    renderHome(); loadChats();
  });
  row.append(main, pin);
  return row;
}
async function renderHome() {
  const hour = new Date().getHours();
  document.getElementById("home-greeting").textContent = hour < 12 ? "Good morning, Umer" : hour < 17 ? "Good afternoon, Umer" : "Good evening, Umer";
  try {
    const res = await fetch("/api/chats"); if (!res.ok) return;
    homeChats = (await res.json()).chats || [];
  } catch { return; }
  const q = document.getElementById("home-search").value.trim().toLowerCase();
  const match = (c) => (!q || (c.title || "").toLowerCase().includes(q)) && (homeFilter === "all" || chatCategory(c.title) === homeFilter);
  const pinned = homeChats.filter((c) => c.pinned && match(c));
  const recent = homeChats.filter((c) => !c.pinned && match(c));
  document.getElementById("home-count").textContent = String(homeChats.length);
  document.getElementById("home-pinned-wrap").classList.toggle("hidden", !pinned.length);
  const pinBox = document.getElementById("home-pinned"); pinBox.innerHTML = "";
  pinned.forEach((c) => pinBox.appendChild(homeRow(c)));
  const box = document.getElementById("home-chats"); box.innerHTML = "";
  if (!recent.length) box.innerHTML = '<p class="page-sub">No chats match. Start a new one.</p>';
  recent.forEach((c) => box.appendChild(homeRow(c)));
}
document.getElementById("home-search").addEventListener("input", renderHome);
document.querySelectorAll(".filter-chip").forEach((chip) => chip.addEventListener("click", () => {
  homeFilter = chip.dataset.filter;
  document.querySelectorAll(".filter-chip").forEach((c) => c.classList.toggle("active", c === chip));
  renderHome();
}));
document.getElementById("home-new-btn").addEventListener("click", async () => { await createNewChat(); showView("chat"); });
document.querySelectorAll("[data-quick]").forEach((card) => card.addEventListener("click", () => {
  const kind = card.dataset.quick;
  if (kind === "security") return showView("security");
  showView("chat");
  if (kind === "voice") { voiceSession = true; startListening(false); }
  if (kind === "screen") sendPrompt("What is on my PC screen right now?");
  if (kind === "pc") sendPrompt("Use my PC: open the browser and search for today's biggest AI news");
}));

function fmtSize(bytes) {
  if (!bytes) return "";
  const gb = bytes / 1073741824;
  return gb >= 1 ? `${gb.toFixed(1)} GB` : `${Math.round(bytes / 1048576)} MB`;
}
async function renderModels() {
  const grid = document.getElementById("models-grid");
  const installedBox = document.getElementById("models-installed");
  grid.innerHTML = '<p class="page-sub">Checking Ollama on your PC...</p>';
  try {
    const res = await fetch("/api/models"); if (!res.ok) throw new Error();
    const data = await res.json();
    const installed = data.installed || [];
    const loaded = new Set((data.loaded || []).map((m) => m.name));
    const byName = new Map(installed.map((m) => [m.name, m]));
    document.getElementById("models-sub").textContent = data.online
      ? `Ollama is online at ${data.ollama_url}. ${installed.length} models installed, all local, all free.`
      : `Ollama is offline at ${data.ollama_url}. Start Ollama on your PC, then refresh this page.`;
    const roles = [["Chat and tools", data.roles.chat, "chat_bubble"], ["Code", data.roles.coder, "code"], ["Vision and Skydive eyes", data.roles.vision, "visibility"]];
    grid.innerHTML = "";
    for (const [label, name, icon] of roles) {
      const info = byName.get(name);
      const card = document.createElement("div"); card.className = "model-card";
      card.innerHTML = `<span class="ms model-icon">${icon}</span><h3></h3><p class="model-name"></p><p class="model-state"></p>`;
      card.querySelector("h3").textContent = label;
      card.querySelector(".model-name").textContent = name;
      card.querySelector(".model-state").textContent = !data.online ? "Ollama offline" : info ? `${loaded.has(name) ? "Loaded now" : "Installed"} · ${fmtSize(info.size)}` : "Not installed";
      if (data.online && !info) {
        const code = document.createElement("code"); code.className = "pull-cmd"; code.textContent = `ollama pull ${name}`;
        card.appendChild(code);
      }
      grid.appendChild(card);
    }
    installedBox.innerHTML = "";
    if (!installed.length) installedBox.textContent = data.online ? "No models installed yet. Run setup_ollama.ps1 on your PC." : "Cannot reach Ollama.";
    for (const m of installed) {
      const row = document.createElement("div"); row.className = "setting-row";
      const text = document.createElement("span"); text.className = "setting-text";
      const strong = document.createElement("strong"); strong.textContent = m.name;
      const small = document.createElement("small");
      small.textContent = `${fmtSize(m.size)}${loaded.has(m.name) ? " · loaded in GPU memory now" : ""}${m.details?.parameter_size ? " · " + m.details.parameter_size : ""}${m.details?.quantization_level ? " · " + m.details.quantization_level : ""}`;
      text.append(strong, small); row.appendChild(text); installedBox.appendChild(row);
    }
  } catch { grid.innerHTML = '<p class="page-sub">Could not load models. Is Midori running on your PC?</p>'; }
}

async function loadShellStatus() {
  try {
    const res = await fetch("/api/status"); if (!res.ok) return null;
    shellStatus = await res.json();
    document.getElementById("conn-dot").classList.toggle("online", !!shellStatus.online);
    document.getElementById("account-sub").textContent = `Local GPU · v${shellStatus.version}`;
    msgInput.placeholder = `Message Midori · ${shellStatus.chat_model}`;
    return shellStatus;
  } catch { return null; }
}
async function renderSettings() {
  const data = await loadShellStatus();
  const engine = document.getElementById("settings-engine");
  engine.innerHTML = "";
  const rows = data ? [
    ["Chat model", data.chat_model], ["Coder model", data.coder_model], ["Vision model", data.vision_model],
    ["Ollama", `${data.ollama_url} · ${data.online ? "online" : "offline"}`],
  ] : [["Engine", "Cannot reach your PC"]];
  for (const [label, value] of rows) {
    const row = document.createElement("div"); row.className = "setting-row";
    row.innerHTML = '<span class="setting-text"><strong></strong><small></small></span>';
    row.querySelector("strong").textContent = label;
    row.querySelector("small").textContent = value;
    engine.appendChild(row);
  }
  document.getElementById("settings-version").textContent = data ? `Midori v${data.version}${data.update_available ? " · update available: v" + data.latest_version : " · up to date check on startup"}` : "Unknown";
  document.getElementById("settings-phone").textContent = `Open ${location.origin} on your phone, same Wi-Fi or Tailscale. Never port-forward this.`;
}
document.getElementById("settings-lock-btn").addEventListener("click", () => document.getElementById("logout-btn").click());
document.getElementById("settings-trusted-btn").addEventListener("click", () => trustedBtn.click());
document.getElementById("settings-speed-btn").addEventListener("click", () => speedBtn.click());
document.getElementById("settings-voice-btn").addEventListener("click", () => voiceBtn.click());
document.getElementById("settings-clear-btn").addEventListener("click", () => { if (confirm("Clear messages in the current chat?")) document.getElementById("clear-btn").click(); });
document.getElementById("settings-update-btn").addEventListener("click", async (e) => {
  e.target.textContent = "Checking...";
  try {
    const res = await fetch("/api/update/check");
    const data = res.ok ? await res.json() : null;
    if (data && data.update_available) { renderUpdate(data); e.target.textContent = `Update to v${data.latest}`; updateBtn.click(); }
    else e.target.textContent = data ? `Up to date (v${data.current})` : "Check failed";
  } catch { e.target.textContent = "Check failed"; }
  renderSettings();
});
document.getElementById("settings-welcome-btn").addEventListener("click", () => openWelcome());

async function openWelcome() {
  const overlay = document.getElementById("welcome-overlay");
  overlay.classList.remove("hidden");
  const box = document.getElementById("welcome-checks");
  box.textContent = "Checking your PC...";
  const data = await loadShellStatus();
  let models = null;
  try { const r = await fetch("/api/models"); if (r.ok) models = await r.json(); } catch {}
  const installed = new Set(((models && models.installed) || []).map((m) => m.name));
  const check = (ok, label, detail) => `<div class="welcome-row"><span class="ms ${ok ? "ok" : "warn"}">${ok ? "check_circle" : "error"}</span><span><strong>${label}</strong><small>${detail}</small></span></div>`;
  box.innerHTML = [
    check(!!(data && data.online), "Ollama", data && data.online ? `Online at ${data.ollama_url}` : "Offline. Start Ollama, or run setup_ollama.ps1."),
    check(installed.has(data?.chat_model), "Chat model", data ? data.chat_model : "Unknown"),
    check(installed.has(data?.vision_model), "Vision model", data ? data.vision_model : "Unknown"),
    check(true, "PIN", "Your PIN locks this app. Anyone with it can control your PC, so keep it private."),
    check(true, "Phone", `Open ${location.origin} on your phone, same Wi-Fi or Tailscale only.`),
    check(true, "Full access", "Off by default. Turn it on only when you want Midori to act without approval taps."),
  ].join("");
}
document.getElementById("welcome-start-btn").addEventListener("click", async () => {
  await fetch("/api/settings/welcomed", { method: "POST" }).catch(() => {});
  document.getElementById("welcome-overlay").classList.add("hidden");
  showView("home");
});
document.getElementById("welcome-settings-btn").addEventListener("click", async () => {
  await fetch("/api/settings/welcomed", { method: "POST" }).catch(() => {});
  document.getElementById("welcome-overlay").classList.add("hidden");
  showView("settings");
});
(async () => {
  const data = await loadShellStatus();
  if (data && !data.welcomed && !appScreen.classList.contains("hidden")) openWelcome();
  else if (data && !data.welcomed) {
    const timer = setInterval(async () => {
      if (!appScreen.classList.contains("hidden")) { clearInterval(timer); openWelcome(); }
    }, 800);
    setTimeout(() => clearInterval(timer), 120000);
  }
})();
