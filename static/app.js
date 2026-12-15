const loginScreen = document.getElementById("login-screen");
const appScreen = document.getElementById("app-screen");
const loginForm = document.getElementById("login-form");
const pinInput = document.getElementById("pin-input");
const loginError = document.getElementById("login-error");
const statusPill = document.getElementById("status-pill");
const chatLog = document.getElementById("chat-log");
const typingBar = document.getElementById("typing-bar");
const chatForm = document.getElementById("chat-form");
const msgInput = document.getElementById("msg-input");

let ws = null;

async function init() {
  const res = await fetch("/api/auth/check");
  if (res.ok) {
    showApp();
  } else {
    loginScreen.classList.remove("hidden");
    appScreen.classList.add("hidden");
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
  await fetch("/api/logout", { method: "POST" });
  if (ws) ws.close();
  location.reload();
});

document.getElementById("clear-btn").addEventListener("click", async () => {
  await fetch("/api/clear", { method: "POST" });
  chatLog.innerHTML = "";
});

async function showApp() {
  loginScreen.classList.add("hidden");
  appScreen.classList.remove("hidden");
  await Promise.all([refreshStatus(), loadHistory()]);
  connectWs();
}

async function refreshStatus() {
  try {
    const res = await fetch("/api/status");
    if (!res.ok) return;
    const data = await res.json();
    if (data.online) {
      statusPill.textContent = `GPU Ready (${data.models.length})`;
      statusPill.className = "pill online";
    } else {
      statusPill.textContent = "Ollama Offline";
      statusPill.className = "pill offline";
    }
  } catch {
    statusPill.textContent = "Offline";
    statusPill.className = "pill offline";
  }
}

async function loadHistory() {
  const res = await fetch("/api/history");
  if (!res.ok) return;
  const data = await res.json();
  chatLog.innerHTML = "";
  for (const m of data.messages) {
    appendMessage(m.role, m.content, m.model, m.image_url);
  }
}

function connectWs() {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/ws/chat`);

  ws.onmessage = (ev) => {
    const data = JSON.parse(ev.data);
    if (data.type === "status") {
      typingBar.textContent = data.text;
      typingBar.classList.remove("hidden");
    } else if (data.type === "message") {
      typingBar.classList.add("hidden");
      appendMessage(data.role, data.content, data.model, data.image_url);
    } else if (data.type === "approval_required") {
      typingBar.classList.add("hidden");
      appendApprovalCard(data);
    } else if (data.type === "action_result") {
      typingBar.classList.add("hidden");
      appendMessage("assistant", data.result, "system", null);
    } else if (data.type === "error") {
      typingBar.classList.add("hidden");
      appendMessage("assistant", `Error: ${data.text}`, "system", null);
    }
  };

  ws.onclose = () => {
    setTimeout(connectWs, 2500);
  };
}

function appendMessage(role, content, model, imageUrl) {
  const div = document.createElement("div");
  div.className = `msg ${role}`;
  div.textContent = content || "";

  if (imageUrl) {
    const img = document.createElement("img");
    img.src = imageUrl;
    img.alt = "PC Screenshot";
    img.onclick = () => window.open(imageUrl, "_blank");
    div.appendChild(img);
  }

  if (model) {
    const meta = document.createElement("div");
    meta.className = "msg-meta";
    meta.textContent = model;
    div.appendChild(meta);
  }

  chatLog.appendChild(div);
  chatLog.scrollTop = chatLog.scrollHeight;
}

function appendApprovalCard(data) {
  const card = document.createElement("div");
  card.className = "approval-card";

  const title = document.createElement("div");
  title.className = "approval-title";
  title.textContent = `Approval Required (${data.tool_name})`;

  const summary = document.createElement("div");
  summary.className = "approval-summary";
  summary.textContent = data.summary;

  const actions = document.createElement("div");
  actions.className = "approval-actions";

  const approveBtn = document.createElement("button");
  approveBtn.className = "btn-approve";
  approveBtn.textContent = "Approve";

  const denyBtn = document.createElement("button");
  denyBtn.className = "btn-deny";
  denyBtn.textContent = "Deny";

  const sendDecision = (approved) => {
    approveBtn.disabled = true;
    denyBtn.disabled = true;
    ws.send(JSON.stringify({ type: "approval", action_id: data.action_id, approved }));
  };

  approveBtn.onclick = () => sendDecision(true);
  denyBtn.onclick = () => sendDecision(false);

  actions.appendChild(approveBtn);
  actions.appendChild(denyBtn);
  card.appendChild(title);
  card.appendChild(summary);
  card.appendChild(actions);

  chatLog.appendChild(card);
  chatLog.scrollTop = chatLog.scrollHeight;
}

function sendPrompt(text) {
  const trimmed = text.trim();
  if (!trimmed || !ws || ws.readyState !== WebSocket.OPEN) return;
  appendMessage("user", trimmed, null, null);
  ws.send(JSON.stringify({ type: "chat", text: trimmed }));
}

chatForm.addEventListener("submit", (e) => {
  e.preventDefault();
  sendPrompt(msgInput.value);
  msgInput.value = "";
});

msgInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    chatForm.requestSubmit();
  }
});

for (const chip of document.querySelectorAll(".chip")) {
  chip.addEventListener("click", () => sendPrompt(chip.dataset.prompt));
}

init();
