use crate::auth::{is_authorized, sign_session, COOKIE_NAME};
use crate::config::Config;
use crate::db::Database;
use crate::llm::{
    base64_decode, base64_encode, OllamaClient, OllamaMessage, StreamEvent, MIDORI_SYSTEM_PROMPT,
};
use crate::skydive::{
    clear_annotation, clear_overlay, cursor_pos, frame_signature, is_sensitive_action,
    show_session_banner, spawn_escape_watcher, SkydiveControl, SkydiveSpeed,
};
use crate::update::{self, UpdateInfo, CURRENT_VERSION};
use crate::tools::{
    computer_action, execute_tool, list_ui_controls, requires_approval, risk_level,
    summarize_action, web_search_async, RiskLevel,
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
    pub skydive: Arc<SkydiveControl>,
    /// Last background update check result, shown in status and UI.
    pub update_info: Arc<std::sync::RwLock<Option<UpdateInfo>>>,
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
struct SkydiveSpeedReq {
    speed: String,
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
    #[serde(rename = "skydive_steer")]
    SkydiveSteer { text: String },
    #[serde(rename = "skydive_stop")]
    SkydiveStop,
    #[serde(rename = "prewarm")]
    Prewarm,
    #[serde(rename = "security_scan")]
    SecurityScan {
        #[serde(default = "default_chat_id")]
        chat_id: String,
        target: String,
        #[serde(default)]
        objective: String,
        #[serde(default)]
        mode: String,
        authorized: bool,
    },
}

#[derive(Serialize)]
struct StatusResp {
    version: String,
    update_available: bool,
    latest_version: Option<String>,
    online: bool,
    trusted_full_access: bool,
    skydive_speed: String,
    skydive_active: bool,
    models: Vec<String>,
    chat_model: String,
    coder_model: String,
    vision_model: String,
    ollama_url: String,
    welcomed: bool,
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
        .route("/api/update/check", get(update_check))
        .route("/api/update/apply", post(update_apply))
        .route(
            "/api/settings/trusted-full-access",
            post(set_trusted_full_access),
        )
        .route("/api/settings/skydive-speed", post(set_skydive_speed))
        .route("/api/skydive/sessions", get(list_skydive_sessions))
        .route(
            "/api/skydive/sessions/{id}/steps",
            get(list_skydive_steps),
        )
        .route("/api/chats", get(list_chats).post(create_chat))
        .route("/api/chats/{id}/rename", post(rename_chat))
        .route("/api/chats/{id}/delete", post(delete_chat))
        .route("/api/chats/{id}/pin", post(pin_chat))
        .route("/api/models", get(list_models))
        .route("/api/settings/welcomed", post(set_welcomed))
        .route("/api/memories", get(list_memories))
        .route("/api/memories/{id}/delete", post(delete_memory))
        .route("/api/reminders", get(list_reminders_api))
        .route("/api/reminders/{id}/delete", post(delete_reminder_api))
        .route("/api/security/operations", get(list_sec_operations))
        .route("/api/security/operations/{id}", get(get_sec_operation))
        .route("/api/security/operations/{id}/graph", get(sec_operation_graph))
        .route(
            "/api/security/operations/{id}/report.md",
            get(sec_operation_report),
        )
        .route("/api/security/sandbox", get(sec_sandbox_status))
        .route("/api/security/sandbox/run", post(sec_sandbox_run))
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
    let (update_available, latest_version) = match state.update_info.read() {
        Ok(guard) => match guard.as_ref() {
            Some(info) => (info.update_available, Some(info.latest.clone())),
            None => (false, None),
        },
        Err(_) => (false, None),
    };
    Json(StatusResp {
        version: CURRENT_VERSION.to_string(),
        update_available,
        latest_version,
        online: health.online,
        trusted_full_access: trusted_full_access(&state),
        skydive_speed: skydive_speed(&state).as_str().to_string(),
        skydive_active: state.skydive.is_active(),
        models: health.models,
        chat_model: state.config.chat_model.clone(),
        coder_model: state.config.coder_model.clone(),
        vision_model: state.config.vision_model.clone(),
        ollama_url: state.config.ollama_url.clone(),
        welcomed: matches!(state.db.get_setting("welcomed"), Ok(Some(ref v)) if v == "1"),
    })
    .into_response()
}


/// Check GitHub Releases for a newer Midori. Auth required, like
/// every other endpoint that reveals or changes PC state.
async fn update_check(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    if state.config.disable_update_check {
        return Json(json!({
            "current": CURRENT_VERSION,
            "latest": CURRENT_VERSION,
            "update_available": false,
            "disabled": true,
            "release_url": "",
            "notes": "Update checks are off (MIDORI_DISABLE_UPDATE_CHECK)."
        }))
        .into_response();
    }
    match update::check_latest(&state.config.update_repo).await {
        Ok(info) => {
            if let Ok(mut guard) = state.update_info.write() {
                *guard = Some(info.clone());
            }
            Json(json!({
                "current": info.current,
                "latest": info.latest,
                "update_available": info.update_available,
                "release_url": info.release_url,
                "notes": info.notes,
            }))
            .into_response()
        }
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

/// Download, verify and stage the update, then exit so the detached
/// updater script can swap files and relaunch Midori. The owner's
/// .env and data folder are preserved by the updater script.
async fn update_apply(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    if state.skydive.is_active() {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "A Skydive session is running. Stop it before updating." })),
        )
            .into_response();
    }
    match update::apply_update(&state.config.update_repo, &state.config.data_dir).await {
        Ok(message) => {
            tracing::warn!("Auto-update staged, exiting for the updater: {message}");
            // Give this response time to reach the phone, then exit.
            // The updater script waits for this PID, swaps the files,
            // and relaunches midori.exe from the install folder.
            tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_millis(900)).await;
                std::process::exit(0);
            });
            Json(json!({ "ok": true, "message": message })).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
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

/// Skydive speed mode. The saved UI toggle wins; until it is used,
/// MIDORI_SKYDIVE_SPEED in .env is the starting value.
fn skydive_speed(state: &Arc<AppState>) -> SkydiveSpeed {
    match state.db.get_setting("skydive_speed") {
        Ok(Some(v)) => SkydiveSpeed::parse(Some(&v)),
        _ => state.config.skydive_speed_default,
    }
}

async fn set_skydive_speed(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<SkydiveSpeedReq>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let speed = SkydiveSpeed::parse(Some(&body.speed));
    match state.db.set_setting("skydive_speed", speed.as_str()) {
        Ok(()) => {
            let _ = state.events_tx.send(json!({
                "type": "skydive_speed",
                "speed": speed.as_str()
            }));
            Json(json!({ "ok": true, "skydive_speed": speed.as_str() })).into_response()
        }
        Err(e) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() })))
                .into_response()
        }
    }
}

async fn list_skydive_sessions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.list_skydive_sessions(30) {
        Ok(sessions) => Json(json!({ "sessions": sessions })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn list_skydive_steps(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.list_skydive_steps(&id) {
        Ok(steps) => Json(json!({ "steps": steps })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}


#[derive(Deserialize)]
struct PinChatReq { pinned: bool }

async fn pin_chat(State(state): State<Arc<AppState>>, headers: HeaderMap, AxumPath(id): AxumPath<String>, Json(req): Json<PinChatReq>) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.set_chat_pinned(&id, req.pinned) {
        Ok(true) => Json(json!({ "ok": true, "pinned": req.pinned })).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "Chat not found" }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn list_models(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    let info = state.ollama.models_info().await;
    Json(json!({
        "online": info.get("online").cloned().unwrap_or(json!(false)),
        "ollama_url": state.config.ollama_url,
        "roles": { "chat": state.config.chat_model, "coder": state.config.coder_model, "vision": state.config.vision_model },
        "installed": info.pointer("/tags/models").cloned().unwrap_or(json!([])),
        "loaded": info.pointer("/ps/models").cloned().unwrap_or(json!([])),
    })).into_response()
}

async fn set_welcomed(State(state): State<Arc<AppState>>, headers: HeaderMap) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }
    match state.db.set_setting("welcomed", "1") {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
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
                // During a Skydive session, stop cleanly through the
                // session flag so the overlay and replay are closed
                // properly. Aborting the task would skip that cleanup.
                state.skydive.request_stop();
                if !state.skydive.is_active() {
                    if let Some(h) = active_turn.take() {
                        h.abort();
                    }
                }
                send_json(&ws_tx, json!({ "type": "stopped" })).await;
            }
            WsClientMsg::SkydiveSteer { text } => {
                if state.skydive.push_steer(&text) {
                    send_json(
                        &ws_tx,
                        json!({ "type": "status", "stage": "computer", "text": format!("Steering noted: {}", text.trim()) }),
                    )
                    .await;
                } else {
                    send_json(
                        &ws_tx,
                        json!({ "type": "status", "stage": "computer", "text": "No active Skydive session to steer." }),
                    )
                    .await;
                }
            }
            WsClientMsg::SkydiveStop => {
                state.skydive.request_stop();
                send_json(
                    &ws_tx,
                    json!({ "type": "status", "stage": "computer", "text": "Stopping the Skydive session..." }),
                )
                .await;
            }
            WsClientMsg::Prewarm => {
                let st = state.clone();
                tokio::spawn(async move {
                    st.ollama.prewarm_vision(&st.config).await;
                });
            }
            WsClientMsg::Chat { chat_id, text, image } => {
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
                // Talking or typing during a Skydive session steers it,
                // exactly like interrupting Skydive mid-task.
                if state.skydive.is_active() && image.is_none() {
                    let _ = state
                        .db
                        .add_message_in_chat(&chat_id, "user", &user_text, None, None);
                    state.skydive.push_steer(&user_text);
                    send_json(
                        &ws_tx,
                        json!({ "type": "status", "stage": "computer", "text": format!("Steering noted: {user_text}") }),
                    )
                    .await;
                    continue;
                }
                if let Some(h) = active_turn.take() {
                    h.abort();
                }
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
                // Spawned, not awaited inline, so steer and stop
                // messages are received while an approval-started
                // computer task is running.
                if let Some(h) = active_turn.take() {
                    h.abort();
                }
                let st = state.clone();
                let tx = ws_tx.clone();
                active_turn = Some(tokio::spawn(async move {
                    handle_approval(&st, &tx, &action_id, approved).await;
                }));
            }
            WsClientMsg::SecurityScan {
                chat_id,
                target,
                objective,
                mode,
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
                    run_security_scan(&state, &ws_tx, &target, &objective, &mode).await;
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

    if state.skydive.is_active() {
        // Let the session loop exit through its cleanup path instead
        // of aborting it mid-step.
        state.skydive.request_stop();
    } else if let Some(h) = active_turn.take() {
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
        let mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("red");
        let (result, ok) = run_security_scan(state, sender, target, objective, mode).await;
        return (result, None, ok);
    }
    // Skydive pauses before permanent deletion even when the owner has
    // pre-approved everything else. Trusted mode keeps that one pause:
    // a 5 second cancellable countdown for delete and shutdown.
    if trusted
        && (name == "delete_file"
            || (name == "system_power"
                && args.get("action").and_then(|v| v.as_str()) == Some("shutdown")))
    {
        let label = if name == "delete_file" {
            format!(
                "Deleting {}",
                args.get("path").and_then(|v| v.as_str()).unwrap_or("file")
            )
        } else {
            "Shutting down the PC".to_string()
        };
        match safety_countdown(state, sender, &label, 50.0, 50.0).await {
            SafetyOutcome::Proceed => {}
            SafetyOutcome::CancelledBySteer => {
                return (
                    format!("Cancelled by your steering note: {label} did not run."),
                    None,
                    false,
                );
            }
            SafetyOutcome::Stopped => {
                return (format!("Stopped: {label} did not run."), None, false);
            }
        }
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

/* ---------- Computer use: full Skydive clone session ---------- */

fn parse_computer_action(raw: &str) -> Option<Value> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str(&raw[start..=end]).ok()
}

async fn capture_screen_bytes(
    state: &Arc<AppState>,
) -> Result<(Vec<u8>, Option<String>), String> {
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
    Ok((bytes, shot.image_url))
}

/// Percent bounds of a zoom crop, used to map coordinates the vision
/// model returns inside the crop back to the full desktop.
#[derive(Clone, Copy)]
struct ZoomCrop {
    left_pct: f64,
    top_pct: f64,
    width_pct: f64,
    height_pct: f64,
}

fn map_zoom_coord(value: f64, crop: Option<ZoomCrop>, horizontal: bool) -> f64 {
    match crop {
        Some(c) if horizontal => c.left_pct + value.clamp(0.0, 100.0) / 100.0 * c.width_pct,
        Some(c) => c.top_pct + value.clamp(0.0, 100.0) / 100.0 * c.height_pct,
        None => value,
    }
}

/// Prepare the frame for the vision model: optional zoom crop around a
/// percent point, then resize to the speed mode's width. Falls back to
/// the raw frame if decoding fails for any reason.
fn prepare_vision_image(
    bytes: &[u8],
    max_width: u32,
    zoom_center: Option<(f64, f64)>,
) -> (String, Option<ZoomCrop>) {
    let Ok(img) = image::load_from_memory(bytes) else {
        return (base64_encode(bytes), None);
    };
    let (full_w, full_h) = (img.width() as f64, img.height() as f64);
    let (mut img, crop) = match zoom_center {
        Some((cx, cy)) => {
            let crop_w = (full_w * 0.4).max(64.0);
            let crop_h = (full_h * 0.4).max(64.0);
            let left = (cx / 100.0 * full_w - crop_w / 2.0).clamp(0.0, (full_w - crop_w).max(0.0));
            let top = (cy / 100.0 * full_h - crop_h / 2.0).clamp(0.0, (full_h - crop_h).max(0.0));
            let cropped = img.crop_imm(
                left as u32,
                top as u32,
                crop_w as u32,
                crop_h as u32,
            );
            let crop = ZoomCrop {
                left_pct: left / full_w * 100.0,
                top_pct: top / full_h * 100.0,
                width_pct: crop_w / full_w * 100.0,
                height_pct: crop_h / full_h * 100.0,
            };
            (cropped, Some(crop))
        }
        None => (img, None),
    };
    if img.width() > max_width {
        let new_h = (img.height() as f64 * max_width as f64 / img.width() as f64) as u32;
        img = img.resize(
            max_width,
            new_h.max(1),
            image::imageops::FilterType::Triangle,
        );
    }
    let mut png = Vec::new();
    if img
        .write_to(
            &mut std::io::Cursor::new(&mut png),
            image::ImageFormat::Png,
        )
        .is_err()
    {
        return (base64_encode(bytes), None);
    }
    (base64_encode(&png), crop)
}

enum SafetyOutcome {
    Proceed,
    CancelledBySteer,
    Stopped,
}

/// Five second cancellable countdown before a sensitive action, with
/// the warning drawn on the PC screen and reported to the phone.
/// Stop cancels it. A steering note cancels just this action.
async fn safety_countdown(
    state: &Arc<AppState>,
    sender: &WsOut,
    label: &str,
    x_pct: f64,
    y_pct: f64,
) -> SafetyOutcome {
    // Claim the control slot when no session is running (trusted-mode
    // delete/shutdown) so steering and stop can reach the countdown.
    let claimed = state.skydive.begin("safety-countdown");
    crate::skydive::annotate(
        &state.config.data_dir,
        x_pct,
        y_pct,
        &format!("{label} in 5s. Stop to cancel."),
        6,
    );
    let mut outcome = SafetyOutcome::Proceed;
    'countdown: for remaining in (1..=5).rev() {
        send_json(
            sender,
            json!({
                "type": "status",
                "stage": "safety",
                "text": format!("Safety pause: {label} in {remaining}s. Stop or steer to cancel.")
            }),
        )
        .await;
        for _ in 0..10 {
            if state.skydive.stop_requested() {
                outcome = SafetyOutcome::Stopped;
                break 'countdown;
            }
            if state.skydive.has_steer() {
                outcome = SafetyOutcome::CancelledBySteer;
                break 'countdown;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
    clear_annotation(&state.config.data_dir);
    if claimed {
        state.skydive.finish("safety-countdown");
    }
    outcome
}

/// Sleep that wakes early when the owner stops the session.
async fn sleep_unless_stopped(state: &Arc<AppState>, millis: u64) -> bool {
    let mut waited = 0;
    while waited < millis {
        if state.skydive.stop_requested() {
            return true;
        }
        let slice = (millis - waited).min(100);
        tokio::time::sleep(std::time::Duration::from_millis(slice)).await;
        waited += slice;
    }
    state.skydive.stop_requested()
}

/// Full Skydive-style session: live frame loop with change detection,
/// steering, overlay banner and annotations, mouse takeover, Escape
/// twice to stop, speed modes, safety countdowns, and replay steps.
/// Returns (result text, final screenshot url, success). Every exit
/// path clears the overlay and closes the replay session.
async fn run_computer_task(
    state: &Arc<AppState>,
    sender: &WsOut,
    task: &str,
    max_steps: usize,
) -> (String, Option<String>, bool) {
    let session_id = format!("sky-{}", uuid::Uuid::new_v4());
    if !state.skydive.begin(&session_id) {
        return (
            "A Skydive session is already running on your PC. Stop it first, or steer it."
                .to_string(),
            None,
            false,
        );
    }
    let speed = skydive_speed(state);
    let _ = state
        .db
        .create_skydive_session(&session_id, task, speed.as_str());
    show_session_banner(
        &state.config.data_dir,
        "Midori is using your PC. Move the mouse or press Esc twice to stop.",
    );
    spawn_escape_watcher(state.skydive.clone(), session_id.clone());
    let started = json!({
        "type": "skydive_session",
        "state": "started",
        "session_id": session_id,
        "task": task,
        "speed": speed.as_str()
    });
    let _ = state.events_tx.send(started.clone());
    send_json(sender, started).await;

    let (result, image_url, ok, status) =
        run_skydive_session(state, sender, task, max_steps, &session_id).await;

    clear_overlay(&state.config.data_dir);
    let _ = state.db.finish_skydive_session(&session_id, status, &result);
    state.skydive.finish(&session_id);
    let ended = json!({
        "type": "skydive_session",
        "state": "ended",
        "session_id": session_id,
        "status": status,
        "result": result
    });
    let _ = state.events_tx.send(ended.clone());
    send_json(sender, ended).await;
    (result, image_url, ok)
}

async fn run_skydive_session(
    state: &Arc<AppState>,
    sender: &WsOut,
    task: &str,
    max_steps: usize,
    session_id: &str,
) -> (String, Option<String>, bool, &'static str) {
    let mut history: Vec<String> = Vec::new();
    let mut steering: Vec<String> = Vec::new();
    let mut latest_image: Option<String> = None;
    let mut prev_signature: Option<u64> = None;
    let mut expected_cursor: Option<(i32, i32)> = None;
    let mut zoom_center: Option<(f64, f64)> = None;
    let mut parse_failures = 0usize;
    let mut last_was_wait = false;

    for step in 1..=max_steps {
        if state.skydive.stop_requested() {
            return (
                format!("Skydive session stopped at step {step}. You are back in control."),
                latest_image,
                false,
                "stopped",
            );
        }
        for note in state.skydive.drain_steer() {
            send_json(
                sender,
                json!({ "type": "status", "stage": "computer", "text": format!("Steering: {note}") }),
            )
            .await;
            history.push(format!("Owner steering: {note}"));
            steering.push(note);
        }

        let speed = skydive_speed(state);
        send_json(
            sender,
            json!({ "type": "status", "stage": "computer", "text": format!("Step {step}: looking at your screen") }),
        )
        .await;

        let (mut frame_bytes, image_url) = match capture_screen_bytes(state).await {
            Ok(pair) => pair,
            Err(e) => {
                return (
                    format!("Computer task stopped: {e}"),
                    latest_image,
                    false,
                    "failed",
                )
            }
        };
        latest_image = image_url.clone();
        let mut signature = frame_signature(&frame_bytes);

        // Live-stream feel: if the screen has not changed since before
        // the last action, the app may still be reacting. Wait once
        // and look again instead of acting on a stale frame.
        if prev_signature == Some(signature) && step > 1 && !last_was_wait {
            send_json(
                sender,
                json!({ "type": "status", "stage": "computer", "text": format!("Step {step}: screen unchanged, waiting a moment") }),
            )
            .await;
            if sleep_unless_stopped(state, speed.settle_ms()).await {
                return (
                    format!("Skydive session stopped at step {step}. You are back in control."),
                    latest_image,
                    false,
                    "stopped",
                );
            }
            if let Ok((bytes, url)) = capture_screen_bytes(state).await {
                frame_bytes = bytes;
                latest_image = url.clone();
                signature = frame_signature(&frame_bytes);
            }
        }

        let (vision_b64, crop) =
            prepare_vision_image(&frame_bytes, speed.vision_max_width(), zoom_center);
        zoom_center = None;

        let ui_controls = if speed == SkydiveSpeed::Default {
            tokio::task::spawn_blocking(list_ui_controls)
                .await
                .unwrap_or_else(|_| "UI controls unavailable.".to_string())
        } else {
            "(skipped on Fastest speed)".to_string()
        };

        let history_text = if history.is_empty() {
            "None yet, this is the first step.".to_string()
        } else {
            history.join("\n")
        };
        let steering_text = if steering.is_empty() {
            "None.".to_string()
        } else {
            steering.join("\n")
        };
        let raw = match state
            .ollama
            .ask_vision_action(
                &state.config,
                task,
                &history_text,
                &steering_text,
                &ui_controls,
                &vision_b64,
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return (
                    format!("Computer task stopped: {e}"),
                    latest_image,
                    false,
                    "failed",
                )
            }
        };

        if state.skydive.stop_requested() {
            return (
                format!("Skydive session stopped at step {step}. You are back in control."),
                latest_image,
                false,
                "stopped",
            );
        }

        let Some(decision) = parse_computer_action(&raw) else {
            parse_failures += 1;
            if parse_failures >= 2 {
                return (
                    "Computer task stopped: my vision model did not return a clear action. Try again, or make the task smaller."
                        .to_string(),
                    latest_image,
                    false,
                    "failed",
                );
            }
            history.push(format!("{step}. Vision reply was unclear, looking again."));
            continue;
        };
        parse_failures = 0;

        let mut action = decision
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .replace('-', "_")
            .replace(' ', "_");
        if action == "press" || action == "hotkey" {
            action = "key".to_string();
        }
        let reason = decision
            .get("reason")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let text = decision
            .get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let raw_x = decision.get("x").and_then(|v| v.as_f64());
        let raw_y = decision.get("y").and_then(|v| v.as_f64());
        let x = raw_x.map(|v| map_zoom_coord(v, crop, true));
        let y = raw_y.map(|v| map_zoom_coord(v, crop, false));
        let x2 = decision
            .get("x2")
            .and_then(|v| v.as_f64())
            .map(|v| map_zoom_coord(v, crop, true));
        let y2 = decision
            .get("y2")
            .and_then(|v| v.as_f64())
            .map(|v| map_zoom_coord(v, crop, false));
        let key = decision
            .get("key")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                decision.get("keys").and_then(|v| v.as_array()).map(|arr| {
                    arr.iter()
                        .filter_map(|k| k.as_str())
                        .collect::<Vec<_>>()
                        .join("+")
                })
            });
        let amount = decision
            .get("amount")
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)));

        // Steering that arrived while the vision model was thinking
        // cancels the pending action and replans with the new note.
        let new_steer = state.skydive.drain_steer();
        if !new_steer.is_empty() && action != "done" {
            for note in new_steer {
                send_json(
                    sender,
                    json!({ "type": "status", "stage": "computer", "text": format!("Steering: {note}") }),
                )
                .await;
                history.push(format!("Owner steering: {note}"));
                steering.push(note);
            }
            let _ = state.db.add_skydive_step(
                session_id,
                step as i64,
                &action,
                &format!("Cancelled by owner steering. Was: {reason}"),
                latest_image.as_deref(),
            );
            continue;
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

        if action == "done" {
            let _ = state.db.add_skydive_step(
                session_id,
                step as i64,
                "done",
                &reason,
                latest_image.as_deref(),
            );
            let summary = if reason.is_empty() {
                "Done.".to_string()
            } else {
                reason
            };
            return (
                format!("Computer task done in {step} step(s): {summary}"),
                latest_image,
                true,
                "done",
            );
        }
        if action == "fail" {
            let _ = state.db.add_skydive_step(
                session_id,
                step as i64,
                "fail",
                &reason,
                latest_image.as_deref(),
            );
            let why = if reason.is_empty() {
                "I got stuck on screen.".to_string()
            } else {
                reason
            };
            return (
                format!("Computer task stopped at step {step}: {why}"),
                latest_image,
                false,
                "failed",
            );
        }

        if action == "annotate" {
            let note = text
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| reason.clone());
            crate::skydive::annotate(
                &state.config.data_dir,
                x.unwrap_or(50.0),
                y.unwrap_or(50.0),
                &note,
                6,
            );
            let _ = state.db.add_skydive_step(
                session_id,
                step as i64,
                "annotate",
                &note,
                latest_image.as_deref(),
            );
            history.push(format!("{step}. annotate {note}"));
            last_was_wait = false;
            if sleep_unless_stopped(state, 600).await {
                return (
                    format!("Skydive session stopped at step {step}. You are back in control."),
                    latest_image,
                    false,
                    "stopped",
                );
            }
            continue;
        }

        if action == "zoom" {
            zoom_center = Some((x.unwrap_or(50.0), y.unwrap_or(50.0)));
            let _ = state.db.add_skydive_step(
                session_id,
                step as i64,
                "zoom",
                &reason,
                latest_image.as_deref(),
            );
            history.push(format!(
                "{step}. zoom around {:.0},{:.0} {}",
                x.unwrap_or(50.0),
                y.unwrap_or(50.0),
                reason
            ));
            last_was_wait = true;
            continue;
        }

        if action == "wait" {
            let _ = state.db.add_skydive_step(
                session_id,
                step as i64,
                "wait",
                &reason,
                latest_image.as_deref(),
            );
            history.push(format!("{step}. wait {reason}"));
            last_was_wait = true;
            let wait_ms = amount
                .map(|a| (a.clamp(1, 5) as u64) * 1000)
                .unwrap_or(1200);
            if sleep_unless_stopped(state, wait_ms).await {
                return (
                    format!("Skydive session stopped at step {step}. You are back in control."),
                    latest_image,
                    false,
                    "stopped",
                );
            }
            continue;
        }

        // Mouse takeover: if the cursor is far from where Midori left
        // it, the owner grabbed the mouse. Hand control back at once.
        if let (Some(expected), Some(now)) = (expected_cursor, cursor_pos()) {
            let dx = (now.0 - expected.0) as f64;
            let dy = (now.1 - expected.1) as f64;
            if (dx * dx + dy * dy).sqrt() > 140.0 {
                let _ = state.db.add_skydive_step(
                    session_id,
                    step as i64,
                    "takeover",
                    "Owner moved the mouse",
                    latest_image.as_deref(),
                );
                return (
                    format!(
                        "You took the mouse back at step {step}, so I stopped. The session replay is saved if you want to see where I got to."
                    ),
                    latest_image,
                    false,
                    "stopped",
                );
            }
        }

        // Safety pause before send, submit, delete, pay and friends.
        if is_sensitive_action(&action, &reason, text.as_deref()) {
            let pause_label = if reason.is_empty() {
                format!("Sensitive action: {action}")
            } else {
                reason.clone()
            };
            match safety_countdown(
                state,
                sender,
                &pause_label,
                x.unwrap_or(50.0),
                y.unwrap_or(50.0),
            )
            .await
            {
                SafetyOutcome::Proceed => {}
                SafetyOutcome::CancelledBySteer => {
                    for note in state.skydive.drain_steer() {
                        history.push(format!("Owner steering: {note}"));
                        steering.push(note);
                    }
                    let _ = state.db.add_skydive_step(
                        session_id,
                        step as i64,
                        &action,
                        &format!("Safety pause cancelled by steering. Was: {reason}"),
                        latest_image.as_deref(),
                    );
                    history.push(format!("{step}. {action} cancelled at the safety pause."));
                    continue;
                }
                SafetyOutcome::Stopped => {
                    return (
                        format!(
                            "Stopped at the safety pause on step {step}. Nothing was sent or deleted."
                        ),
                        latest_image,
                        false,
                        "stopped",
                    );
                }
            }
        }

        let _ = state.db.add_skydive_step(
            session_id,
            step as i64,
            &action,
            &reason,
            latest_image.as_deref(),
        );
        prev_signature = Some(signature);
        let action_clone = action.clone();
        let done = tokio::task::spawn_blocking(move || {
            computer_action(
                &action_clone,
                x,
                y,
                x2,
                y2,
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
                    if reason.is_empty() {
                        String::new()
                    } else {
                        format!("({reason})")
                    }
                ));
            }
            Ok(Err(e)) => {
                return (
                    format!("Computer task stopped at step {step}: {e}"),
                    latest_image,
                    false,
                    "failed",
                );
            }
            Err(e) => {
                return (
                    format!("Computer task stopped at step {step}: {e}"),
                    latest_image,
                    false,
                    "failed",
                );
            }
        }

        if matches!(
            action.as_str(),
            "click" | "double_click" | "right_click" | "drag" | "move" | "type" | "scroll"
        ) {
            expected_cursor = cursor_pos();
        }
        last_was_wait = false;

        if sleep_unless_stopped(state, speed.settle_ms()).await {
            return (
                format!("Skydive session stopped at step {step}. You are back in control."),
                latest_image,
                false,
                "stopped",
            );
        }
    }

    (
        format!(
            "Computer task stopped after {max_steps} steps without finishing. The last screenshot shows where I got to. Give me a smaller next task and I will continue."
        ),
        latest_image,
        false,
        "failed",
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

/* ---------- Security mode, fuller Decepticon style ---------- */

fn unauthorized() -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "ok": false, "error": "Unauthorized" })),
    )
}

async fn list_sec_operations(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return unauthorized().into_response();
    }
    match state.db.list_sec_operations(50) {
        Ok(ops) => {
            let items: Vec<Value> = ops
                .iter()
                .map(|op| {
                    json!({
                        "id": op.id,
                        "host": op.host,
                        "objective": op.objective,
                        "mode": op.mode,
                        "status": op.status,
                        "score": op.score,
                        "created_at": op.created_at,
                        "finished_at": op.finished_at,
                        "diff": serde_json::from_str::<Value>(&op.diff_json).unwrap_or(json!({})),
                    })
                })
                .collect();
            Json(json!({ "ok": true, "operations": items })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn get_sec_operation(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return unauthorized().into_response();
    }
    match state.db.get_sec_operation(&id) {
        Ok(Some(op)) => {
            let findings = state.db.list_sec_findings(&id).unwrap_or_default();
            Json(json!({
                "ok": true,
                "operation": op,
                "findings": findings,
                "agents": crate::security::AGENTS,
            }))
            .into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Operation not found" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn sec_operation_graph(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return unauthorized().into_response();
    }
    match state.db.sec_graph(&id) {
        Ok((entities, relations)) => Json(json!({
            "ok": true,
            "entities": entities,
            "relations": relations,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn sec_operation_report(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return unauthorized().into_response();
    }
    match state.db.get_sec_operation(&id) {
        Ok(Some(op)) => {
            let filename = format!("midori-security-{}-{}.md", op.host, &op.id[..8.min(op.id.len())]);
            (
                [
                    (header::CONTENT_TYPE, "text/markdown; charset=utf-8".to_string()),
                    (
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename=\"{filename}\""),
                    ),
                ],
                op.report,
            )
                .into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "Operation not found" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn sec_sandbox_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return unauthorized().into_response();
    }
    Json(json!({
        "ok": true,
        "tools": crate::security::sandbox_availability(),
        "trusted_full_access": trusted_full_access(&state),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct SandboxRunReq {
    tool: String,
    target: String,
    #[serde(default)]
    operation_id: String,
    #[serde(default)]
    authorized: bool,
    #[serde(default)]
    approved: bool,
}

async fn sec_sandbox_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<SandboxRunReq>,
) -> impl IntoResponse {
    if !is_authorized(&headers, &state.config.secret) {
        return unauthorized().into_response();
    }
    if !body.authorized {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "ok": false,
                "error": "Sandbox tools need your authorization confirmation for this one host."
            })),
        )
            .into_response();
    }
    if !trusted_full_access(&state) && !body.approved {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "ok": false,
                "approval_required": true,
                "error": "Approve this sandbox tool run first, or turn on trusted full access."
            })),
        )
            .into_response();
    }
    // Scope is the operation host when an operation is named, else the
    // target itself after validation. Either way the allowlist builder
    // rejects anything that does not clean to exactly that host.
    let scope = if body.operation_id.trim().is_empty() {
        body.target.clone()
    } else {
        match state.db.get_sec_operation(body.operation_id.trim()) {
            Ok(Some(op)) => op.host,
            _ => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "ok": false, "error": "Operation not found" })),
                )
                    .into_response()
            }
        }
    };
    match crate::security::run_sandbox_tool(&body.tool, &body.target, &scope).await {
        Ok(output) => {
            if !body.operation_id.trim().is_empty() {
                let _ = state.db.append_sec_evidence(
                    body.operation_id.trim(),
                    &format!("{} on {}", body.tool, scope),
                    &output,
                );
            }
            let _ = state.db.add_message(
                "assistant",
                &format!("Sandbox {} output for {}:\n\n```text\n{}\n```", body.tool, scope, output),
                Some("system"),
                None,
            );
            Json(json!({ "ok": true, "tool": body.tool, "target": scope, "output": output }))
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn run_security_scan(
    state: &Arc<AppState>,
    sender: &WsOut,
    target_raw: &str,
    objective: &str,
    mode: &str,
) -> (String, bool) {
    let Some(host) = crate::security::clean_target(target_raw) else {
        return (
            "Security operation stopped: give me one valid host, like example.com.".to_string(),
            false,
        );
    };
    let mode = if mode == "blue" { "blue" } else { "red" };
    let previous = state
        .db
        .previous_sec_finding_keys(&host, None)
        .unwrap_or_default();
    let progress_tx = sender.clone();
    let progress: crate::security::ProgressFn = Arc::new(move |value: Value| {
        let _ = progress_tx.send(value);
    });
    let result = match crate::security::run_operation(
        &host,
        objective,
        mode,
        &previous,
        Some(progress),
    )
    .await
    {
        Ok(result) => result,
        Err(e) => return (format!("Security operation failed: {e}"), false),
    };
    let operation_id = uuid::Uuid::new_v4().to_string();
    if let Err(e) = state.db.save_sec_operation(&operation_id, &result, None) {
        tracing::warn!("save security operation failed: {e}");
    }
    send_json(
        sender,
        json!({
            "type": "security_operation",
            "operation_id": operation_id,
            "host": result.host,
            "mode": result.mode,
            "score": result.score,
            "findings": result.findings,
            "agents": result.agents,
            "diff": result.diff,
            "plan": result.plan,
        }),
    )
    .await;

    let objective_line = if objective.trim().is_empty() {
        "General security posture check.".to_string()
    } else {
        objective.trim().to_string()
    };
    let system_prompt = if mode == "blue" {
        "You are Midori's blue team lead for an authorized assessment. Read the findings and write a short defense verdict: hardening score meaning in one line, the remediation order, and what to retest first. Be direct, no fluff, never invent findings that are not in the summary."
    } else {
        "You are Midori's security analyst for an authorized test. Read the findings and write a short verdict: overall risk in one line, the top fixes in priority order, and the next authorized check worth running. Be direct, no fluff, never invent findings that are not in the summary."
    };
    let verdict = state
        .ollama
        .ask_chat(
            &state.config,
            system_prompt,
            &format!("Objective: {objective_line}\n\n{}", result.summary),
        )
        .await
        .unwrap_or_else(|e| {
            format!(
                "Model verdict unavailable ({e}). Fallback: score {}/100 with {} findings. Work the Blue Team priority queue in the report from the top, then retest.",
                result.score,
                result.findings.len()
            )
        });
    let full_report = format!(
        "{}\n## {} verdict\n\n{}\n",
        result.report,
        if mode == "blue" { "Blue team" } else { "Analyst" },
        verdict
    );
    let _ = state
        .db
        .update_sec_operation_verdict(&operation_id, &verdict, &full_report);
    (
        format!(
            "{}\n### {} verdict\n\n{}\n\nOperation saved. Open the SECURITY tab for the plan, graph, history, sandbox tools, and the full report download.",
            result.summary,
            if mode == "blue" { "Blue team" } else { "Analyst" },
            verdict
        ),
        true,
    )
}
