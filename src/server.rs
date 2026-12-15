use crate::auth::{is_authorized, sign_session, COOKIE_NAME};
use crate::config::Config;
use crate::db::Database;
use crate::llm::{
    base64_decode, base64_encode, OllamaClient, OllamaMessage, StreamEvent, MIDORI_SYSTEM_PROMPT,
};
use crate::tools::{
    computer_action, execute_tool, requires_approval, risk_level, summarize_action,
    web_search_async, RiskLevel,
};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path as AxumPath, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Json},
    routing::{get, post},
    Router,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc};
use tower_http::services::ServeDir;

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub db: Database,
    pub ollama: OllamaClient,
    pub events_tx: broadcast::Sender<Value>,
}

type WsOut = mpsc::UnboundedSender<Value>;

#[derive(Deserialize)]
struct LoginReq {
    pin: String,
}

#[derive(Deserialize)]
struct ChatQuery {
    #[serde(default = "default_chat_id")]
    chat_id: String,
}

fn default_chat_id() -> String {
    "default".to_string()
}

#[derive(Deserialize)]
struct CreateChatReq {
    #[serde(default)]
    title: String,
}

#[derive(Deserialize)]
struct TrustedFullAccessReq {
    enabled: bool,
}

#[derive(Deserialize)]
struct RenameChatReq {
    title: String,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum WsClientMsg {
    #[serde(rename = "chat")]
    Chat {
        #[serde(default = "default_chat_id")]
        chat_id: String,
        text: String,
        /// Optional photo from the phone, raw base64 JPEG (no data URL).
        #[serde(default)]
        image: Option<String>,
    },
    #[serde(rename = "stop")]
    Stop,
    #[serde(rename = "regenerate")]
    Regenerate {
        #[serde(default = "default_chat_id")]
        chat_id: String,
    },
    #[serde(rename = "approval")]
    Approval { action_id: String, approved: bool },
    #[serde(rename = "security_scan")]
    SecurityScan {
        #[serde(default = "default_chat_id")]
        chat_id: String,
        target: String,
        #[serde(default)]
        objective: String,
        authorized: bool,
    },
}

#[derive(Serialize)]
struct StatusResp {
    online: bool,
    trusted_full_access: bool,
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
        .route(
            "/api/settings/trusted-full-access",
            post(set_trusted_full_access),
        )
        .route("/api/chats", get(list_chats).post(create_chat))
        .route("/api/chats/{id}/rename", post(rename_chat))
        .route("/api/chats/{id}/delete", post(delete_chat))
        .route("/api/memories", get(list_memories))
        .route("/api/memories/{id}/delete", post(delete_memory))
        .route("/api/reminders", get(list_reminders_api))
        .route("/api/reminders/{id}/delete", post(delete_reminder_api))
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
        trusted_full_access: trusted_full_access(&state),
        models: health.models,
        chat_model: state.config.chat_model.clone(),
        coder_model: state.config.coder_model.clone(),
        vision_model: state.config.vision_model.clone(),
    })
    .into_response()
}

/// Trusted full-access mode: the owner has pre-approved risky PC actions,
/// so they run without an approval tap. The saved UI toggle wins; until it
/// is used, MIDORI_TRUSTED_FULL_ACCESS in .env is the starting value.
fn trusted_full_access(state: &Arc<AppState>) -> bool {
    state
        .db
        .trusted_full_access()
        .unwrap_or(state.config.trusted_full_access_default)
}

async fn set_trusted_full_access(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<TrustedFullAccessReq>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.set_trusted_full_access(body.enabled) {
        Ok(()) => {
            tracing::warn!(
                "Trusted full-access mode turned {}",
                if body.enabled { "ON" } else { "OFF" }
            );
            // Tell every connected phone/browser so the banner stays honest.
            let _ = state.events_tx.send(json!({
                "type": "trusted_full_access",
                "enabled": body.enabled
            }));
            Json(json!({ "ok": true, "trusted_full_access": body.enabled })).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() })))
                .into_response()
        }
    }
}

async fn list_chats(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.list_chats() {
        Ok(chats) => Json(json!({ "chats": chats })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn create_chat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<CreateChatReq>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let id = format!("chat-{}", uuid::Uuid::new_v4());
    match state.db.create_chat(&id, &body.title) {
        Ok(chat) => Json(json!({ "chat": chat })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn rename_chat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<RenameChatReq>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.rename_chat(&id, &body.title) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn delete_chat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.delete_chat(&id) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn list_memories(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.list_memories(50) {
        Ok(memories) => Json(json!({ "memories": memories })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn delete_memory(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<i64>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let _ = state.db.delete_memory_matching(&id.to_string());
    Json(json!({ "ok": true })).into_response()
}

async fn list_reminders_api(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.list_reminders() {
        Ok(reminders) => Json(json!({ "reminders": reminders })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn delete_reminder_api(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<i64>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let _ = state.db.delete_reminder(id);
    Json(json!({ "ok": true })).into_response()
}

async fn history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<ChatQuery>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.recent_messages_for_chat(&q.chat_id, 60) {
        Ok(messages) => Json(json!({ "messages": messages })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn clear_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<ChatQuery>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let _ = state.db.clear_messages_for_chat(&q.chat_id);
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

async fn send_json(sender: &WsOut, val: Value) {
    let _ = sender.send(val);
}

async fn send_stream_event(sender: &WsOut, event: StreamEvent) {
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
    let (mut ws_sink, mut receiver) = socket.split();
    let (ws_tx, mut ws_rx) = mpsc::unbounded_channel::<Value>();
    let mut events_rx = state.events_tx.subscribe();

    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(val) = ws_rx.recv() => {
                    if ws_sink.send(Message::Text(val.to_string().into())).await.is_err() {
                        break;
                    }
                }
                Ok(evt) = events_rx.recv() => {
                    if ws_sink.send(Message::Text(evt.to_string().into())).await.is_err() {
                        break;
                    }
                }
                else => break,
            }
        }
    });

    let mut active_turn: Option<tokio::task::JoinHandle<()>> = None;

    while let Some(Ok(msg)) = receiver.next().await {
        let Message::Text(raw) = msg else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<WsClientMsg>(&raw) else {
            send_json(&ws_tx, json!({ "type": "error", "text": "Invalid message format" })).await;
            continue;
        };

        match parsed {
            WsClientMsg::Stop => {
                if let Some(h) = active_turn.take() {
                    h.abort();
                    send_json(&ws_tx, json!({ "type": "stopped" })).await;
                }
            }
            WsClientMsg::Chat { chat_id, text, image } => {
                if let Some(h) = active_turn.take() {
                    h.abort();
                }
                let trimmed = text.trim();
                let image = image.filter(|i| !i.trim().is_empty());
                if trimmed.is_empty() && image.is_none() {
                    continue;
                }
                let user_text = if trimmed.is_empty() {
                    "What is in this photo?".to_string()
                } else {
                    trimmed.to_string()
                };
                let mut image_url: Option<String> = None;
                if let Some(b64) = &image {
                    if b64.len() > 12_000_000 {
                        send_json(
                            &ws_tx,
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
                            send_json(&ws_tx, json!({ "type": "error", "text": e })).await;
                            continue;
                        }
                    }
                }
                let _ = state
                    .db
                    .add_message_in_chat(&chat_id, "user", &user_text, None, image_url.as_deref());
                let _ = state.db.maybe_auto_title_chat(&chat_id, &user_text);

                let st = state.clone();
                let tx = ws_tx.clone();
                active_turn = Some(tokio::spawn(async move {
                    run_chat_turn(&st, &tx, &chat_id, &user_text, image.as_deref()).await;
                }));
            }
            WsClientMsg::Regenerate { chat_id } => {
                if let Some(h) = active_turn.take() {
                    h.abort();
                }
                match state.db.prepare_regenerate(&chat_id) {
                    Ok(Some(last_user)) => {
                        let st = state.clone();
                        let tx = ws_tx.clone();
                        active_turn = Some(tokio::spawn(async move {
                            run_chat_turn(&st, &tx, &chat_id, &last_user.content, None).await;
                        }));
                    }
                    Ok(None) => {
                        send_json(&ws_tx, json!({ "type": "error", "text": "Nothing to regenerate yet." })).await;
                    }
                    Err(e) => {
                        send_json(&ws_tx, json!({ "type": "error", "text": e.to_string() })).await;
                    }
                }
            }
            WsClientMsg::Approval { action_id, approved } => {
                handle_approval(&state, &ws_tx, &action_id, approved).await;
            }
            WsClientMsg::SecurityScan {
                chat_id,
                target,
                objective,
                authorized,
            } => {
                if !authorized {
                    send_json(
                        &ws_tx,
                        json!({ "type": "error", "text": "Security mode needs your authorization confirmation: only scan targets you own or are authorized to test." }),
                    )
                    .await;
                    continue;
                }
                let label = format!("Security scan: {target}");
                let _ = state.db.add_message_in_chat(&chat_id, "user", &label, None, None);
                let (result, ok) =
                    run_security_scan(&state, &ws_tx, &target, &objective).await;
                let _ = state.db.add_message_in_chat(&chat_id, "assistant", &result, Some("system"), None);
                send_json(
                    &ws_tx,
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

    if let Some(h) = active_turn.take() {
        h.abort();
    }
    writer.abort();
}

async fn run_chat_turn(
    state: &Arc<AppState>,
    sender: &WsOut,
    chat_id: &str,
    user_text: &str,
    image_b64: Option<&str>,
) {
    let mut system_prompt = MIDORI_SYSTEM_PROMPT.to_string();
    if let Ok(memories) = state.db.list_memories(30) {
        if !memories.is_empty() {
            system_prompt.push_str("\n\n[Long-term memory across chats]\n");
            for m in memories {
                system_prompt.push_str(&format!("- (#{}) {}\n", m.id, m.content));
            }
        }
    }

    let trusted_at_start = trusted_full_access(state);
    if trusted_at_start {
        system_prompt.push_str(
            "\n\n[Trusted full-access mode is ON. The owner has pre-approved risky PC actions, so tools run without an approval tap. Carry the task through to completion in this turn: act, check the result with a tool, and keep going until it is done or truly blocked. Still stop for passwords, payments and captchas, and only delete files or shut the PC down when the owner actually asked for that.]",
        );
    }

    let mut llm_messages = vec![OllamaMessage {
        role: "system".to_string(),
        content: system_prompt,
        tool_calls: None,
        images: None,
    }];

    if let Ok(history) = state.db.recent_messages_for_chat(chat_id, 14) {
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

    let max_rounds = if trusted_at_start { 12 } else { 5 };
    for _round in 0..max_rounds {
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
            let _ = state.db.add_message_in_chat(
                chat_id,
                "assistant",
                &content,
                Some(&active_model),
                latest_image.as_deref(),
            );
            send_json(
                sender,
                json!({
                    "type": "message",
                    "chat_id": chat_id,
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

            // Risky tools always land in the actions audit log. Normally
            // they then wait for the approval tap; in trusted full-access
            // mode the owner has pre-approved them, so they run now and
            // the result goes back to the model in the same turn.
            let trusted = trusted_full_access(state);
            let mut trusted_action: Option<(String, String)> = None;
            if risk_level(&name) == RiskLevel::Risky {
                let action_id = uuid::Uuid::new_v4().to_string();
                let summary = summarize_action(&name, &args);
                let args_str = args.to_string();
                if let Err(e) = state.db.create_action(&action_id, &name, &args_str, &summary) {
                    send_json(sender, json!({ "type": "error", "text": e.to_string() })).await;
                    return;
                }
                if requires_approval(&name, trusted) {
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
                trusted_action = Some((action_id, summary));
            }

            let tool_text = if let Some((action_id, summary)) = trusted_action {
                send_json(
                    sender,
                    json!({
                        "type": "status",
                        "stage": "trusted",
                        "text": format!("Trusted full access: {summary}")
                    }),
                )
                .await;
                let (result, image_url, ok) =
                    execute_risky_tool(state, sender, &name, &args, trusted).await;
                let _ = state.db.update_action_status(
                    &action_id,
                    if ok { "executed" } else { "failed" },
                    Some(&result),
                );
                if let Some(img) = image_url {
                    latest_image = Some(img);
                }
                result
            } else if name == "ask_coder" {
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
            } else if name == "web_search" {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").to_string();
                send_json(
                    sender,
                    json!({ "type": "status", "stage": "tool", "text": format!("Searching web: {query}") }),
                )
                .await;
                web_search_async(&query).await
            } else if name == "remember_fact" {
                let fact = args.get("fact").and_then(|v| v.as_str()).unwrap_or("");
                if fact.trim().is_empty() {
                    "Cannot save an empty memory.".to_string()
                } else {
                    match state.db.add_memory(fact) {
                        Ok(m) => format!("Saved to long-term memory (#{}): {}", m.id, m.content),
                        Err(e) => format!("Memory error: {e}"),
                    }
                }
            } else if name == "forget_fact" {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                match state.db.delete_memory_matching(query) {
                    Ok(n) => format!("Removed {n} matching memory item(s)."),
                    Err(e) => format!("Memory error: {e}"),
                }
            } else if name == "set_reminder" {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("Timer done");
                let secs = args.get("in_seconds").and_then(|v| v.as_i64()).unwrap_or(0);
                let mins = args.get("in_minutes").and_then(|v| v.as_i64()).unwrap_or(0);
                let due = if secs > 0 || mins > 0 {
                    Some(Utc::now() + ChronoDuration::seconds(secs + mins * 60))
                } else if let Some(iso) = args.get("at_iso").and_then(|v| v.as_str()) {
                    DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&Utc))
                } else {
                    None
                };
                match due {
                    Some(dt) => match state.db.add_reminder(text, &dt.to_rfc3339()) {
                        Ok(r) => format!("Reminder #{} set for {}: {}", r.id, r.due_at, r.text),
                        Err(e) => format!("Reminder error: {e}"),
                    },
                    None => "Please provide in_seconds, in_minutes, or an RFC3339 at_iso timestamp.".to_string(),
                }
            } else if name == "list_reminders" {
                match state.db.list_reminders() {
                    Ok(list) if list.is_empty() => "No active reminders.".to_string(),
                    Ok(list) => list
                        .into_iter()
                        .map(|r| format!("#{} [{}] {}", r.id, r.due_at, r.text))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Err(e) => format!("Reminder error: {e}"),
                }
            } else if name == "cancel_reminder" {
                let id = args.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                match state.db.delete_reminder(id) {
                    Ok(n) if n > 0 => format!("Cancelled reminder #{id}."),
                    Ok(_) => format!("No active reminder #{id} found."),
                    Err(e) => format!("Reminder error: {e}"),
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
        json!({ "type": "error", "text": format!("Stopped after {max_rounds} tool rounds.") }),
    )
    .await;
}

/// Run one risky tool now. Shared by the approval tap and by trusted
/// full-access mode. Returns (result text, image url, success).
async fn execute_risky_tool(
    state: &Arc<AppState>,
    sender: &WsOut,
    name: &str,
    args: &Value,
    trusted: bool,
) -> (String, Option<String>, bool) {
    if name == "computer_task" {
        let task = args.get("task").and_then(|v| v.as_str()).unwrap_or("");
        let max_steps = if trusted { 50 } else { 15 };
        return run_computer_task(state, sender, task, max_steps).await;
    }
    if name == "security_scan" {
        let target = args.get("target").and_then(|v| v.as_str()).unwrap_or("");
        let objective = args
            .get("objective")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let (result, ok) = run_security_scan(state, sender, target, objective).await;
        return (result, None, ok);
    }
    let screenshots_dir = state.config.screenshots_dir.clone();
    let tool_name = name.to_string();
    let args = args.clone();
    let res = tokio::task::spawn_blocking(move || {
        execute_tool(&tool_name, &args, &screenshots_dir)
    })
    .await;
    match res {
        Ok(Ok(out)) => (out.text, out.image_url, true),
        Ok(Err(e)) => (e, None, false),
        Err(e) => (format!("Execution error: {e}"), None, false),
    }
}

async fn handle_approval(
    state: &Arc<AppState>,
    sender: &WsOut,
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
    let trusted = trusted_full_access(state);
    let (result, image_url, ok) =
        execute_risky_tool(state, sender, &action.tool_name, &args, trusted).await;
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

/// Look, act, look again. Every step reported live. 15 steps normally,
/// 50 in trusted full-access mode.
/// Returns (result text, final screenshot url, success).
async fn run_computer_task(
    state: &Arc<AppState>,
    sender: &WsOut,
    task: &str,
    max_steps: usize,
) -> (String, Option<String>, bool) {
    let mut history: Vec<String> = Vec::new();
    let mut latest_image: Option<String> = None;

    for step in 1..=max_steps {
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
            "Computer task stopped after {max_steps} steps without finishing. The last screenshot shows where I got to. Give me a smaller next task and I will continue."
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
    sender: &WsOut,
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
