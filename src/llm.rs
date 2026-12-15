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
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OllamaToolCall>>,
}

#[derive(Debug, Deserialize)]
struct ChatChunk {
    #[serde(default)]
    message: Option<OllamaMessage>,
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
You have tools to inspect the PC (CPU/GPU/RAM stats, screenshots, files, processes, clipboard) and to perform actions (write/delete files, open apps, kill processes, power actions, media play/pause/next/previous, volume up/down/mute/set, copy text to clipboard, run terminal commands).
- Use tools whenever the user asks about their PC, files, apps, music, volume, clipboard, or screen. For music or video requests call `media_control`; for volume call `volume_control`; do not just say you did it.
- `run_command` and `clipboard_write` need the user's approval on their phone, so state the exact command or text plainly. Prefer a dedicated safe tool over a shell command when one fits.
- For coding, scripting, or debugging requests, call `ask_coder` so `qwen2.5-coder:3b` handles the code.
- Never fabricate tool outputs or file contents.";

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
        let mut full_thinking = String::new();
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
                                full_thinking.push_str(&think);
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
            thinking: if full_thinking.is_empty() {
                None
            } else {
                Some(full_thinking)
            },
            tool_calls: if collected_tools.is_empty() {
                None
            } else {
                Some(collected_tools)
            },
        })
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
}
