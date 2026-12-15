use crate::config::Config;
use crate::tools::ollama_tool_schemas;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct OllamaClient {
    http: Client,
    pub base_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OllamaToolCall {
    pub function: OllamaToolFunction,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OllamaToolFunction {
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OllamaMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OllamaToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct StreamMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<OllamaToolCall>>,
}

#[derive(Debug, Deserialize)]
struct ChatChunk {
    #[serde(default)]
    message: Option<StreamMessage>,
    #[serde(default)]
    done: bool,
}

#[derive(Debug)]
pub enum StreamEvent {
    ThinkDelta(String),
    ContentDelta(String),
}

#[derive(Debug, Serialize)]
pub struct OllamaHealth {
    pub online: bool,
    pub models: Vec<String>,
}

pub const MIDORI_SYSTEM_PROMPT: &str = "\
You are Midori, a sharp, loyal, uncensored Jarvis-style AI assistant running locally on the user's Windows PC GPU and controlled from their phone.
Be concise, direct, and helpful—mobile screens are small.
You have tools to inspect the PC (CPU/GPU/RAM stats, screenshots, files, processes), search the web (`web_search`), remember facts across chats (`remember_fact`, `forget_fact`), manage timers/reminders (`set_reminder`, `list_reminders`, `cancel_reminder`), and perform actions (write/delete files, open apps, kill processes, power actions).
- Use `web_search` for current events, facts you are unsure about, or online info, and cite the returned source URLs as markdown links.
- Use `remember_fact` when the user shares a preference, name, goal, or asks you to remember something.
- Use `set_reminder` when the user asks for a timer or reminder.
- Use tools whenever the user asks about their PC, files, apps, or screen.
- For coding, scripting, or debugging requests, call `ask_coder` so `qwen2.5-coder:3b` handles the code.
- Never fabricate tool outputs, URLs, or file contents.";

impl OllamaClient {
    pub fn new(base_url: &str) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(240))
            .build()
            .expect("reqwest client");
        Self {
            http,
            base_url: base_url.to_string(),
        }
    }

    pub async fn models_info(&self) -> Value {
        let tags_url = format!("{}/api/tags", self.base_url);
        let ps_url = format!("{}/api/ps", self.base_url);
        let tags = match self.http.get(&tags_url).timeout(Duration::from_secs(3)).send().await {
            Ok(resp) if resp.status().is_success() => resp.json().await.unwrap_or_default(),
            _ => Value::Null,
        };
        let ps = match self.http.get(&ps_url).timeout(Duration::from_secs(3)).send().await {
            Ok(resp) if resp.status().is_success() => resp.json().await.unwrap_or_default(),
            _ => Value::Null,
        };
        serde_json::json!({ "online": !tags.is_null(), "tags": tags, "ps": ps })
    }

    pub async fn health(&self) -> OllamaHealth {
        let url = format!("{}/api/tags", self.base_url);
        match self.http.get(&url).timeout(Duration::from_secs(3)).send().await {
            Ok(resp) if resp.status().is_success() => {
                let body: Value = resp.json().await.unwrap_or_default();
                let models = body
                    .get("models")
                    .and_then(|m| m.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| item.get("name").and_then(|n| n.as_str()).map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                OllamaHealth {
                    online: true,
                    models,
                }
            }
            _ => OllamaHealth {
                online: false,
                models: vec![],
            },
        }
    }

    pub async fn chat_stream_with_tools(
        &self,
        model: &str,
        messages: &[OllamaMessage],
        tx: mpsc::UnboundedSender<StreamEvent>,
    ) -> Result<OllamaMessage, String> {
        let url = format!("{}/api/chat", self.base_url);
        let payload = json!({
            "model": model,
            "messages": messages,
            "tools": ollama_tool_schemas(),
            "stream": true,
            "think": true,
            "keep_alive": "15m",
            "options": {
                "num_predict": 1024,
                "num_ctx": 4096
            }
        });

        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("Cannot reach Ollama at {}: {e}", self.base_url))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("Ollama error ({status}): {text}"));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = Vec::<u8>::new();
        let mut full_content = String::new();
        let mut collected_tools: Vec<OllamaToolCall> = Vec::new();

        while let Some(item) = stream.next().await {
            let bytes = item.map_err(|e| format!("Stream read error: {e}"))?;
            buf.extend_from_slice(&bytes);

            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line_str = String::from_utf8_lossy(&line).trim().to_string();
                if line_str.is_empty() {
                    continue;
                }
                if let Ok(chunk) = serde_json::from_str::<ChatChunk>(&line_str) {
                    if let Some(msg) = chunk.message {
                        if let Some(think) = msg.thinking {
                            if !think.is_empty() {
                                let _ = tx.send(StreamEvent::ThinkDelta(think));
                            }
                        }
                        if !msg.content.is_empty() {
                            full_content.push_str(&msg.content);
                            let _ = tx.send(StreamEvent::ContentDelta(msg.content));
                        }
                        if let Some(tc) = msg.tool_calls {
                            collected_tools.extend(tc);
                        }
                    }
                    if chunk.done {
                        break;
                    }
                }
            }
        }

        Ok(OllamaMessage {
            role: "assistant".to_string(),
            content: full_content,
            tool_calls: if collected_tools.is_empty() {
                None
            } else {
                Some(collected_tools)
            },
            images: None,
        })
    }

    pub async fn ask_chat(
        &self,
        config: &Config,
        system: &str,
        prompt: &str,
    ) -> Result<String, String> {
        let url = format!("{}/api/chat", self.base_url);
        let payload = json!({
            "model": config.chat_model,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": prompt }
            ],
            "stream": false,
            "think": false,
            "keep_alive": "15m",
            "options": {
                "num_predict": 512,
                "num_ctx": 4096
            }
        });

        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("Cannot reach Ollama chat model: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("Chat model error ({status}): {text}"));
        }

        let parsed: ChatChunk = resp
            .json()
            .await
            .map_err(|e| format!("Invalid chat response: {e}"))?;
        Ok(parsed.message.map(|m| m.content).unwrap_or_default())
    }

    pub async fn ask_coder(&self, config: &Config, task: &str) -> Result<String, String> {
        let url = format!("{}/api/chat", self.base_url);
        let payload = json!({
            "model": config.coder_model,
            "messages": [
                {
                    "role": "system",
                    "content": "You are Midori's coding specialist (qwen2.5-coder:3b). Provide clean, accurate, concise code and explanations."
                },
                {
                    "role": "user",
                    "content": task
                }
            ],
            "stream": false,
            "keep_alive": "5m",
            "options": {
                "num_predict": 1024,
                "num_ctx": 4096
            }
        });

        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("Cannot reach Ollama coder model: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("Coder model error ({status}): {text}"));
        }

        let parsed: ChatChunk = resp
            .json()
            .await
            .map_err(|e| format!("Invalid coder response: {e}"))?;
        Ok(parsed.message.map(|m| m.content).unwrap_or_default())
    }

    pub async fn ask_vision(
        &self,
        config: &Config,
        prompt: &str,
        image_b64: &str,
    ) -> Result<String, String> {
        let url = format!("{}/api/chat", self.base_url);
        let payload = json!({
            "model": config.vision_model,
            "messages": [
                {
                    "role": "user",
                    "content": prompt,
                    "images": [image_b64]
                }
            ],
            "stream": false,
            "keep_alive": "10m"
        });

        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("Cannot reach Ollama vision model: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("Vision model error ({status}): {text}"));
        }

        let parsed: ChatChunk = resp
            .json()
            .await
            .map_err(|e| format!("Invalid vision response: {e}"))?;
        Ok(parsed.message.map(|m| m.content).unwrap_or_default())
    }

    /// Load the vision model into GPU memory ahead of a session so the
    /// first look is not a cold start. Fire and forget: errors ignored.
    pub async fn prewarm_vision(&self, config: &Config) {
        let url = format!("{}/api/generate", self.base_url);
        let payload = json!({
            "model": config.vision_model,
            "prompt": "ok",
            "stream": false,
            "keep_alive": "10m",
            "options": { "num_predict": 1 }
        });
        let _ = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(25))
            .json(&payload)
            .send()
            .await;
    }

    pub async fn ask_vision_action(
        &self,
        config: &Config,
        goal: &str,
        history: &str,
        steering: &str,
        ui_controls: &str,
        image_b64: &str,
    ) -> Result<String, String> {
        let prompt = format!(
            "You are Midori, controlling a Windows PC in a live session to complete this goal: {goal}\n\
             Previous steps:\n{history}\n\
             Steering notes from the owner (newest last, follow them):\n{steering}\n\
             Named UI controls in the foreground window, with percent centers:\n{ui_controls}\n\
             Look at the current screenshot. Coordinates are percent of the whole desktop, x and y from 0 to 100. Prefer the exact center of a named UI control when one matches your target. Return ONLY a single JSON object with the next action:\n\
             {{\"action\":\"click|double_click|right_click|drag|type|key|scroll|move|annotate|zoom|wait|done|fail\",\"x\":0,\"y\":0,\"x2\":0,\"y2\":0,\"text\":\"\",\"key\":\"\",\"amount\":0,\"reason\":\"short explanation\"}}\n\
             Rules:\n\
             - click, double_click, right_click, move: set x and y. drag: set x, y, x2, y2.\n\
             - type: set x, y and text. It clicks the field, then pastes the text.\n\
             - key: set key like enter, tab, esc, ctrl+s, alt+f4.\n\
             - scroll: set x, y and amount (negative scrolls down, positive up).\n\
             - annotate: draw a circle and label on screen instead of clicking. Use it when the owner asks how to do something, where a control is, or to be shown. Put the label in text, then use done next step if the teaching is complete.\n\
             - zoom: set x and y when the target is too small to read or click accurately. The next screenshot will be a close crop around that point.\n\
             - wait: the app is loading. done: the goal is visibly complete. fail: you are stuck or blocked.\n\
             - Stop with fail if the screen asks for a password, a payment, or a captcha. Never type credentials.\n\
             - One action only. Make the reason name the exact control or text you are acting on, especially for send, submit, delete, or pay actions."
        );
        self.ask_vision(config, &prompt, image_b64).await
    }
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((n >> 18) & 63) as usize] as char);
        out.push(B64_TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let clean = input
        .split(',')
        .next_back()
        .unwrap_or(input)
        .trim();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in clean.bytes() {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("Invalid base64 character".to_string()),
        } as u32;
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}
