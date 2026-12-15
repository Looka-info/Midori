use crate::auth::{is_authorized, sign_session, COOKIE_NAME};
use crate::config::Config;
use crate::db::Database;
use crate::llm::{
    base64_decode, base64_encode, OllamaClient, OllamaMessage, StreamEvent, MIDORI_SYSTEM_PROMPT,
};
use crate::tools::{computer_action, execute_tool, risk_level, summarize_action, RiskLevel};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Json},
    routing::{get, post},
    Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use tower_http::services::ServeDir;

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub db: Database,
    pub ollama: OllamaClient,
}

#[derive(Deserialize)]
struct LoginReq {
    pin: String,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum WsClientMsg {
    #[serde(rename = "chat")]
    Chat {
        text: String,
        /// Optional photo from the phone, raw base64 JPEG (no data URL).
        #[serde(default)]
        image: Option<String>,
    },
    #[serde(rename = "approval")]
    Approval { action_id: String, approved: bool },
    #[serde(rename = "security_scan")]
    SecurityScan {
        target: String,
        #[serde(default)]
        objective: String,
        authorized: bool,
    },
}

#[derive(Serialize)]
struct StatusResp {
    online: bool,
    models: Vec<String>,
    chat_model: String,
    coder_model: String,
    vision_model: String,
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let screenshots_service = ServeDir::new(&state.config.screenshots_dir);

    Router::new()
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/style.css", get(serve_css))
        .route("/app.js", get(serve_js))
        .route("/manifest.json", get(serve_manifest))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/auth/check", get(auth_check))
        .route("/api/status", get(status))
        .route("/api/history", get(history))
        .route("/api/clear", post(clear_history))
        .route("/ws/chat", get(ws_handler))
        .nest_service("/screenshots", screenshots_service)
        .with_state(state)
}

async fn serve_index() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        include_str!("../static/index.html"),
    )
}

async fn serve_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/style.css"),
    )
}

async fn serve_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        include_str!("../static/app.js"),
    )
}

async fn serve_manifest() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/manifest+json; charset=utf-8")],
        include_str!("../static/manifest.json"),
    )
}

async fn login(
    State(state): State<Arc<AppState>>,
    Json(body): Json<LoginReq>,
) -> impl IntoResponse {
    if body.pin.trim() != state.config.pin {
        return (
            StatusCode::UNAUTHORIZED,
            HeaderMap::new(),
            Json(json!({ "ok": false, "error": "Invalid PIN" })),
        );
    }

    let token = sign_session(&state.config.secret);
    let mut headers = HeaderMap::new();
    let cookie = format!("{COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000");
    headers.insert(header::SET_COOKIE, cookie.parse().unwrap());

    (StatusCode::OK, headers, Json(json!({ "ok": true })))
}

async fn logout() -> impl IntoResponse {
    let mut headers = HeaderMap::new();
    let cookie = format!("{COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    headers.insert(header::SET_COOKIE, cookie.parse().unwrap());
    (StatusCode::OK, headers, Json(json!({ "ok": true })))
}

async fn auth_check(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if is_authorized(&headers, &state.config.secret) {
        (StatusCode::OK, Json(json!({ "authenticated": true })))
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "authenticated": false })),
        )
    }
}

async fn status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let health = state.ollama.health().await;
    Json(StatusResp {
        online: health.online,
        models: health.models,
        chat_model: state.config.chat_model.clone(),
        coder_model: state.config.coder_model.clone(),
        vision_model: state.config.vision_model.clone(),
    })
    .into_response()
}

async fn history(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.recent_messages(60) {
        Ok(messages) => Json(json!({ "messages": messages })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn clear_history(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let _ = state.db.clear_messages();
    Json(json!({ "ok": true })).into_response()
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    }
    ws.on_upgrade(|socket| handle_socket(socket, state))
}

async fn send_json(sender: &mut futures_util::stream::SplitSink<WebSocket, Message>, val: Value) {
    let _ = sender.send(Message::Text(val.to_string().into())).await;
}

async fn send_stream_event(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    event: StreamEvent,
) {
    match event {
        StreamEvent::ThinkDelta(text) => {
            send_json(sender, json!({ "type": "thinking_delta", "text": text })).await;
        }
        StreamEvent::ContentDelta(text) => {
            send_json(sender, json!({ "type": "content_delta", "text": text })).await;
        }
    }
}

async fn handle_socket(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();

    while let Some(Ok(msg)) = receiver.next().await {
        let Message::Text(raw) = msg else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<WsClientMsg>(&raw) else {
            send_json(&mut sender, json!({ "type": "error", "text": "Invalid message format" })).await;
            continue;
        };

        match parsed {
            WsClientMsg::Chat { text, image } => {
                let trimmed = text.trim();
                let image = image.filter(|i| !i.trim().is_empty());
                if trimmed.is_empty() && image.is_none() {
                    continue;
                }
                let user_text = if trimmed.is_empty() {
                    "What is in this photo?"
                } else {
                    trimmed
                };
                // Save the photo so it stays in chat history.
                let mut image_url: Option<String> = None;
                if let Some(b64) = &image {
                    if b64.len() > 12_000_000 {
                        send_json(
                            &mut sender,
                            json!({ "type": "error", "text": "That photo is too large. Try a smaller one." }),
                        )
                        .await;
                        continue;
                    }
                    match base64_decode(b64) {
                        Ok(bytes) => {
                            let filename = format!("upload-{}.jpg", uuid::Uuid::new_v4());
                            let path = state.config.screenshots_dir.join(&filename);
                            if std::fs::write(&path, bytes).is_ok() {
                                image_url = Some(format!("/screenshots/{filename}"));
                            }
                        }
                        Err(e) => {
                            send_json(&mut sender, json!({ "type": "error", "text": e })).await;
                            continue;
                        }
                    }
                }
                let _ = state
                    .db
                    .add_message("user", user_text, None, image_url.as_deref());
                run_chat_turn(&state, &mut sender, user_text, image.as_deref()).await;
            }
            WsClientMsg::Approval { action_id, approved } => {
                handle_approval(&state, &mut sender, &action_id, approved).await;
            }
            WsClientMsg::SecurityScan {
                target,
                objective,
                authorized,
            } => {
                if !authorized {
                    send_json(
                        &mut sender,
                        json!({ "type": "error", "text": "Security mode needs your authorization confirmation: only scan targets you own or are authorized to test." }),
                    )
                    .await;
                    continue;
                }
                let label = format!("Security scan: {target}");
                let _ = state.db.add_message("user", &label, None, None);
                let (result, ok) =
                    run_security_scan(&state, &mut sender, &target, &objective).await;
                let _ = state.db.add_message("assistant", &result, Some("system"), None);
                send_json(
                    &mut sender,
                    json!({
                        "type": "security_result",
                        "status": if ok { "executed" } else { "failed" },
                        "result": result
                    }),
                )
                .await;
            }
        }
    }
}

async fn run_chat_turn(
    state: &Arc<AppState>,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    user_text: &str,
    image_b64: Option<&str>,
) {
    let mut llm_messages = vec![OllamaMessage {
        role: "system".to_string(),
        content: MIDORI_SYSTEM_PROMPT.to_string(),
        tool_calls: None,
        images: None,
    }];

    if let Ok(history) = state.db.recent_messages(10) {
        for m in history {
            llm_messages.push(OllamaMessage {
                role: m.role,
                content: m.content,
                tool_calls: None,
                images: None,
            });
        }
    }

    // Eyes: if a photo came with the message, look at it first and give
    // the chat model the vision report, so Midori answers in character.
    if let Some(b64) = image_b64 {
        send_json(
            sender,
            json!({ "type": "status", "stage": "vision", "text": format!("Looking at your photo with {}", state.config.vision_model) }),
        )
        .await;
        match state.ollama.ask_vision(&state.config, user_text, b64).await {
            Ok(report) => {
                llm_messages.push(OllamaMessage {
                    role: "user".to_string(),
                    content: format!(
                        "[Photo attached to my message. Your vision report of it:]\n{report}\n[Answer my message using this report.]"
                    ),
                    tool_calls: None,
                    images: None,
                });
            }
            Err(e) => {
                send_json(sender, json!({ "type": "error", "text": e })).await;
                return;
            }
        }
    }

    let mut latest_image: Option<String> = None;
    let mut active_model = state.config.chat_model.clone();

    for _round in 0..5 {
        send_json(
            sender,
            json!({ "type": "status", "stage": "thinking", "text": format!("Thinking with {active_model}") }),
        )
        .await;

        // Stream the model's thinking and answer tokens to the phone as they
        // are generated, so the UI can show a live "thinking" state instead
        // of a blank wait.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        let ollama = state.ollama.clone();
        let model = state.config.chat_model.clone();
        let messages = llm_messages.clone();
        let mut task =
            tokio::spawn(async move { ollama.chat_stream_with_tools(&model, &messages, tx).await });

        let reply_result = loop {
            tokio::select! {
                Some(event) = rx.recv() => {
                    send_stream_event(sender, event).await;
                }
                joined = &mut task => {
                    while let Ok(event) = rx.try_recv() {
                        send_stream_event(sender, event).await;
                    }
                    break match joined {
                        Ok(result) => result,
                        Err(e) => Err(format!("Chat task failed: {e}")),
                    };
                }
            }
        };

        let reply = match reply_result {
            Ok(m) => m,
            Err(e) => {
                send_json(sender, json!({ "type": "error", "text": e })).await;
                return;
            }
        };

        let tool_calls = reply.tool_calls.clone().unwrap_or_default();
        if tool_calls.is_empty() {
            let content = reply.content.trim().to_string();
            let _ = state.db.add_message(
                "assistant",
                &content,
                Some(&active_model),
                latest_image.as_deref(),
            );
            send_json(
                sender,
                json!({
                    "type": "message",
                    "role": "assistant",
                    "content": content,
                    "model": active_model,
                    "image_url": latest_image
                }),
            )
            .await;
            return;
        }

        llm_messages.push(reply);

        for call in tool_calls {
            let name = call.function.name;
            let args = call.function.arguments;

            if risk_level(&name) == RiskLevel::Risky {
                let action_id = uuid::Uuid::new_v4().to_string();
                let summary = summarize_action(&name, &args);
                let args_str = args.to_string();
                if let Err(e) = state.db.create_action(&action_id, &name, &args_str, &summary) {
                    send_json(sender, json!({ "type": "error", "text": e.to_string() })).await;
                    return;
                }
                send_json(
                    sender,
                    json!({
                        "type": "approval_required",
                        "action_id": action_id,
                        "tool_name": name,
                        "summary": summary,
                        "args": args
                    }),
                )
                .await;
                return;
            }

            let tool_text = if name == "ask_coder" {
                active_model = state.config.coder_model.clone();
                let task = args
                    .get("task")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                send_json(
                    sender,
                    json!({ "type": "status", "stage": "coder", "text": format!("Asking {} to write the code", state.config.coder_model) }),
                )
                .await;
                match state.ollama.ask_coder(&state.config, &task).await {
                    Ok(ans) => ans,
                    Err(e) => format!("Coder error: {e}"),
                }
            } else if name == "look_at_screen" {
                let question = args
                    .get("question")
                    .and_then(|v| v.as_str())
                    .unwrap_or("What is on this screen?")
                    .to_string();
                send_json(
                    sender,
                    json!({ "type": "status", "stage": "vision", "text": format!("Looking at your screen with {}", state.config.vision_model) }),
                )
                .await;
                let screenshots_dir = state.config.screenshots_dir.clone();
                let shot = tokio::task::spawn_blocking(move || {
                    execute_tool("take_screenshot", &json!({}), &screenshots_dir)
                })
                .await;
                match shot {
                    Ok(Ok(out)) => {
                        if let Some(img) = &out.image_url {
                            latest_image = Some(img.clone());
                        }
                        let file = out
                            .image_url
                            .as_deref()
                            .and_then(|u| u.rsplit('/').next())
                            .map(|name| state.config.screenshots_dir.join(name));
                        match file.and_then(|path| std::fs::read(path).ok()) {
                            Some(bytes) => {
                                let b64 = base64_encode(&bytes);
                                match state
                                    .ollama
                                    .ask_vision(&state.config, &question, &b64)
                                    .await
                                {
                                    Ok(report) => format!(
                                        "Vision report of the PC screen:\n{report}"
                                    ),
                                    Err(e) => format!("Vision error: {e}"),
                                }
                            }
                            None => "Tool error: screenshot file could not be read".to_string(),
                        }
                    }
                    Ok(Err(e)) => format!("Tool error: {e}"),
                    Err(e) => format!("Task join error: {e}"),
                }
            } else {
                send_json(
                    sender,
                    json!({ "type": "status", "stage": "tool", "text": format!("Running {name}") }),
                )
                .await;
                let screenshots_dir = state.config.screenshots_dir.clone();
                let name_clone = name.clone();
                let args_clone = args.clone();
                let res = tokio::task::spawn_blocking(move || {
                    execute_tool(&name_clone, &args_clone, &screenshots_dir)
                })
                .await;

                match res {
                    Ok(Ok(out)) => {
                        if let Some(img) = out.image_url {
                            latest_image = Some(img);
                        }
                        out.text
                    }
                    Ok(Err(e)) => format!("Tool error: {e}"),
                    Err(e) => format!("Task join error: {e}"),
                }
            };

            llm_messages.push(OllamaMessage {
                role: "tool".to_string(),
                content: tool_text,
                tool_calls: None,
                images: None,
            });
        }
    }

    send_json(
        sender,
        json!({ "type": "error", "text": "Stopped after 5 tool rounds." }),
    )
    .await;
}

async fn handle_approval(
    state: &Arc<AppState>,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    action_id: &str,
    approved: bool,
) {
    let Ok(Some(action)) = state.db.get_action(action_id) else {
        send_json(sender, json!({ "type": "error", "text": "Action not found" })).await;
        return;
    };
    if action.status != "pending" {
        send_json(
            sender,
            json!({ "type": "error", "text": format!("Action already {}", action.status) }),
        )
        .await;
        return;
    }

    if !approved {
        let _ = state.db.update_action_status(action_id, "denied", Some("Denied by user"));
        let msg = format!("Denied: {}", action.summary);
        let _ = state.db.add_message("assistant", &msg, Some("system"), None);
        send_json(
            sender,
            json!({
                "type": "action_result",
                "action_id": action_id,
                "status": "denied",
                "result": msg
            }),
        )
        .await;
        return;
    }

    send_json(
        sender,
        json!({ "type": "status", "text": format!("Executing {}...", action.tool_name) }),
    )
    .await;

    let args: Value = serde_json::from_str(&action.args_json).unwrap_or_default();

    // Computer use runs its own look-act loop here, after approval.
    if action.tool_name == "computer_task" {
        let task = args
            .get("task")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let (result, image_url, ok) = run_computer_task(state, sender, &task).await;
        let status = if ok { "executed" } else { "failed" };
        let _ = state
            .db
            .update_action_status(action_id, status, Some(&result));
        let _ = state
            .db
            .add_message("assistant", &result, Some("system"), image_url.as_deref());
        send_json(
            sender,
            json!({
                "type": "action_result",
                "action_id": action_id,
                "status": status,
                "result": result,
                "image_url": image_url
            }),
        )
        .await;
        return;
    }

    if action.tool_name == "security_scan" {
        let target = args
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let objective = args
            .get("objective")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let (result, ok) = run_security_scan(state, sender, &target, &objective).await;
        let status = if ok { "executed" } else { "failed" };
        let _ = state
            .db
            .update_action_status(action_id, status, Some(&result));
        let _ = state
            .db
            .add_message("assistant", &result, Some("system"), None);
        send_json(
            sender,
            json!({
                "type": "action_result",
                "action_id": action_id,
                "status": status,
                "result": result
            }),
        )
        .await;
        return;
    }

    let screenshots_dir = state.config.screenshots_dir.clone();
    let tool_name = action.tool_name.clone();
    let res = tokio::task::spawn_blocking(move || execute_tool(&tool_name, &args, &screenshots_dir))
        .await;

    match res {
        Ok(Ok(out)) => {
            let _ = state
                .db
                .update_action_status(action_id, "executed", Some(&out.text));
            let _ = state
                .db
                .add_message("assistant", &out.text, Some("system"), out.image_url.as_deref());
            send_json(
                sender,
                json!({
                    "type": "action_result",
                    "action_id": action_id,
                    "status": "executed",
                    "result": out.text
                }),
            )
            .await;
        }
        Ok(Err(e)) => {
            let _ = state.db.update_action_status(action_id, "failed", Some(&e));
            let _ = state.db.add_message("assistant", &e, Some("system"), None);
            send_json(
                sender,
                json!({
                    "type": "action_result",
                    "action_id": action_id,
                    "status": "failed",
                    "result": e
                }),
            )
            .await;
        }
        Err(e) => {
            let err = format!("Execution error: {e}");
            let _ = state.db.update_action_status(action_id, "failed", Some(&err));
            send_json(
                sender,
                json!({
                    "type": "action_result",
                    "action_id": action_id,
                    "status": "failed",
                    "result": err
                }),
            )
            .await;
        }
    }
}

/* ---------- Computer use, Skydive style ---------- */

fn parse_computer_action(raw: &str) -> Option<Value> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str(&raw[start..=end]).ok()
}

async fn capture_screen_b64(state: &Arc<AppState>) -> Result<(String, Option<String>), String> {
    let screenshots_dir = state.config.screenshots_dir.clone();
    let shot = tokio::task::spawn_blocking(move || {
        execute_tool("take_screenshot", &json!({}), &screenshots_dir)
    })
    .await
    .map_err(|e| format!("Screenshot task failed: {e}"))??;
    let file = shot
        .image_url
        .as_deref()
        .and_then(|u| u.rsplit('/').next())
        .map(|name| state.config.screenshots_dir.join(name));
    let bytes = file
        .and_then(|path| std::fs::read(path).ok())
        .ok_or("Screenshot file could not be read")?;
    Ok((base64_encode(&bytes), shot.image_url))
}

/// Look, act, look again. Max 15 steps, every step reported live.
/// Returns (result text, final screenshot url, success).
async fn run_computer_task(
    state: &Arc<AppState>,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    task: &str,
) -> (String, Option<String>, bool) {
    const MAX_STEPS: usize = 15;
    let mut history: Vec<String> = Vec::new();
    let mut latest_image: Option<String> = None;

    for step in 1..=MAX_STEPS {
        send_json(
            sender,
            json!({ "type": "status", "stage": "computer", "text": format!("Step {step}: looking at your screen") }),
        )
        .await;

        let (b64, image_url) = match capture_screen_b64(state).await {
            Ok(pair) => pair,
            Err(e) => return (format!("Computer task stopped: {e}"), latest_image, false),
        };
        latest_image = image_url;

        let history_text = if history.is_empty() {
            "None yet, this is the first step.".to_string()
        } else {
            history.join("\n")
        };
        let raw = match state
            .ollama
            .ask_vision_action(&state.config, task, &history_text, &b64)
            .await
        {
            Ok(r) => r,
            Err(e) => return (format!("Computer task stopped: {e}"), latest_image, false),
        };

        let Some(decision) = parse_computer_action(&raw) else {
            return (
                "Computer task stopped: my vision model did not return a clear action. Try again, or make the task smaller.".to_string(),
                latest_image,
                false,
            );
        };
        let action = decision
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let reason = decision
            .get("reason")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if action == "done" {
            let summary = if reason.is_empty() {
                "Done.".to_string()
            } else {
                reason
            };
            return (
                format!("Computer task done in {step} step(s): {summary}"),
                latest_image,
                true,
            );
        }
        if action == "fail" {
            let why = if reason.is_empty() {
                "I got stuck on screen.".to_string()
            } else {
                reason
            };
            return (
                format!("Computer task stopped at step {step}: {why}"),
                latest_image,
                false,
            );
        }

        let label = if reason.is_empty() {
            format!("Step {step}: {action}")
        } else {
            format!("Step {step}: {reason}")
        };
        send_json(
            sender,
            json!({ "type": "status", "stage": "computer", "text": label }),
        )
        .await;

        let x = decision.get("x").and_then(|v| v.as_f64());
        let y = decision.get("y").and_then(|v| v.as_f64());
        let text = decision
            .get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let key = decision
            .get("key")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let amount = decision.get("amount").and_then(|v| v.as_i64());
        let action_clone = action.clone();
        let done = tokio::task::spawn_blocking(move || {
            computer_action(
                &action_clone,
                x,
                y,
                text.as_deref(),
                key.as_deref(),
                amount,
            )
        })
        .await;

        match done {
            Ok(Ok(_)) => {
                history.push(format!(
                    "{step}. {action} {}",
                    if reason.is_empty() { String::new() } else { format!("({reason})") }
                ));
            }
            Ok(Err(e)) => {
                return (
                    format!("Computer task stopped at step {step}: {e}"),
                    latest_image,
                    false,
                );
            }
            Err(e) => {
                return (
                    format!("Computer task stopped at step {step}: {e}"),
                    latest_image,
                    false,
                );
            }
        }

        // Let the UI settle before the next look.
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
    }

    (
        format!(
            "Computer task stopped after {MAX_STEPS} steps without finishing. The last screenshot shows where I got to. Give me a smaller next task and I will continue."
        ),
        latest_image,
        false,
    )
}

#[cfg(test)]
mod computer_tests {
    use super::parse_computer_action;

    #[test]
    fn parses_plain_and_wrapped_json() {
        let v = parse_computer_action(r#"{"action":"click","x":50,"y":20}"#).unwrap();
        assert_eq!(v["action"], "click");
        let v = parse_computer_action("Here is my action: {\"action\":\"done\",\"reason\":\"ok\"} done").unwrap();
        assert_eq!(v["action"], "done");
        assert!(parse_computer_action("no json here").is_none());
    }
}

/* ---------- Security mode, Decepticon style ---------- */

async fn run_security_scan(
    state: &Arc<AppState>,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    target_raw: &str,
    objective: &str,
) -> (String, bool) {
    let Some(host) = crate::tools::clean_target(target_raw) else {
        return (
            "Security scan stopped: give me one valid host, like example.com.".to_string(),
            false,
        );
    };

    for phase in [
        format!("Recon agent: resolving {host} and mapping open ports"),
        "Web agent: HTTPS headers, redirect, exposed files".to_string(),
        "Orchestrator: ranking findings by severity".to_string(),
    ] {
        send_json(
            sender,
            json!({ "type": "status", "stage": "security", "text": phase }),
        )
        .await;
    }

    let host_clone = host.clone();
    let report = match tokio::task::spawn_blocking(move || {
        crate::tools::security_scan_native(&host_clone)
    })
    .await
    {
        Ok(r) => r,
        Err(e) => return (format!("Security scan failed: {e}"), false),
    };

    send_json(
        sender,
        json!({ "type": "status", "stage": "security", "text": "Analyst agent: Midori is writing the verdict" }),
    )
    .await;

    let objective_line = if objective.trim().is_empty() {
        "General security posture check.".to_string()
    } else {
        objective.trim().to_string()
    };
    let verdict = state
        .ollama
        .ask_chat(
            &state.config,
            "You are Midori's security analyst for an authorized test. Read the native scan findings and write a short verdict: overall risk in one line, the top fixes in priority order, and the next authorized check worth running. Be direct, no fluff, never invent findings that are not in the report.",
            &format!("Objective: {objective_line}\n\n{report}"),
        )
        .await
        .unwrap_or_else(|e| format!("Analyst verdict unavailable ({e}). The raw findings above still stand."));

    (
        format!("{report}\n### Analyst verdict\n\n{verdict}"),
        true,
    )
}
