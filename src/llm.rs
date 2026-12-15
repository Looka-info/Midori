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
    /// Base64 images for vision models, Ollama `images` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
}

/// Small base64 encoder so vision needs no extra crate.
pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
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
- You have eyes. When the user sends a photo, a vision report of it is included in the conversation; answer from that report. When the user asks what is on their screen, to read the screen, or to explain an error or window, call `look_at_screen`. Call `take_screenshot` only when they just want the picture sent to their phone.
- You can use the PC like a person. For multi-step screen work (open a site and search, navigate an app, click through settings, fill a form they described) call `computer_task` with the full task. It needs their approval tap before it starts. Prefer instant tools when one fits.
- Security mode: for checking the security of a site or host the user owns or is authorized to test, call `security_scan` with that single target. It needs their approval tap. Never scan targets they do not own or lack authorization for; ask about authorization if it is unclear.
- Never fabricate tool outputs, file contents, or things in a photo or screenshot that the vision report does not mention.";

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
            images: None,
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

    /// Look at one image with the vision model and report what is in it.
    /// `image_b64` is raw base64, no data URL prefix.
    pub async fn ask_vision(
        &self,
        config: &Config,
        question: &str,
        image_b64: &str,
    ) -> Result<String, String> {
        let url = format!("{}/api/chat", self.base_url);
        let payload = json!({
            "model": config.vision_model,
            "messages": [
                {
                    "role": "system",
                    "content": "You are Midori's eyes. Report exactly what is in the image: the scene, objects, people, layout, and every readable piece of text, word for word where you can. For a computer screen, name the open apps and windows, visible errors, and important buttons or values. Answer the user's question from the image. Never invent details you cannot see; say when something is blurry or unreadable."
                },
                {
                    "role": "user",
                    "content": question,
                    "images": [image_b64]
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
            .map_err(|e| format!("Cannot reach Ollama vision model: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if text.contains("not found") {
                return Err(format!(
                    "Vision model {} is not downloaded yet. Run setup_ollama.ps1 again, or: ollama pull {}",
                    config.vision_model, config.vision_model
                ));
            }
            return Err(format!("Vision model error ({status}): {text}"));
        }

        let parsed: ChatChunk = resp
            .json()
            .await
            .map_err(|e| format!("Invalid vision response: {e}"))?;
        let report = parsed.message.map(|m| m.content).unwrap_or_default();
        if report.trim().is_empty() {
            Err("Vision model returned an empty report.".to_string())
        } else {
            Ok(report)
        }
    }

    /// Computer use brain: given the task, step history, and a screenshot,
    /// return the raw next-action JSON from the vision model.
    pub async fn ask_vision_action(
        &self,
        config: &Config,
        task: &str,
        history: &str,
        image_b64: &str,
    ) -> Result<String, String> {
        let url = format!("{}/api/chat", self.base_url);
        let user_prompt = format!(
            "Task: {task}\n\nSteps already done:\n{history}\n\nThis screenshot is the current screen. Reply with the single next action as JSON only."
        );
        let payload = json!({
            "model": config.vision_model,
            "messages": [
                {
                    "role": "system",
                    "content": "You are Midori's computer-use brain, like ChatGPT Skydive. You see a screenshot of a Windows PC and choose ONE next action toward the task. Reply with ONLY a JSON object, no other text:\n{\"action\":\"click|double_click|right_click|type|key|scroll|wait|done|fail\",\"x\":0-100,\"y\":0-100,\"text\":\"text to type\",\"key\":\"enter or ctrl+l\",\"amount\":-5,\"reason\":\"short human sentence\"}\nCoordinates x and y are percent of screen width and height, pointing at the center of the target element. Rules: one small step at a time. To type into a field, first click it in one step, then use type in the next. Use key for enter, tab, esc, ctrl+l (address bar), ctrl+a, alt+tab, win. Scroll amount is wheel notches, negative scrolls down. Use wait when a page or app is loading. Use done only when the task is visibly complete, and put the result in reason. Use fail when stuck, or when the screen asks for a password, payment, captcha, or anything the user must do themselves; explain in reason. Never invent elements you cannot see. If the needed app is not open, click its taskbar icon or use key win and type its name."
                },
                {
                    "role": "user",
                    "content": user_prompt,
                    "images": [image_b64]
                }
            ],
            "stream": false,
            "keep_alive": "5m",
            "options": {
                "num_predict": 300,
                "num_ctx": 4096,
                "temperature": 0.1
            }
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
            if text.contains("not found") {
                return Err(format!(
                    "Vision model {} is not downloaded yet. Run setup_ollama.ps1 again, or: ollama pull {}",
                    config.vision_model, config.vision_model
                ));
            }
            return Err(format!("Vision model error ({status}): {text}"));
        }

        let parsed: ChatChunk = resp
            .json()
            .await
            .map_err(|e| format!("Invalid vision response: {e}"))?;
        Ok(parsed.message.map(|m| m.content).unwrap_or_default())
    }
}

/// Small base64 decoder for photos sent from the phone.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Result<u32, String> {
        match byte {
            b'A'..=b'Z' => Ok((byte - b'A') as u32),
            b'a'..=b'z' => Ok((byte - b'a' + 26) as u32),
            b'0'..=b'9' => Ok((byte - b'0' + 52) as u32),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("Invalid base64 image data".to_string()),
        }
    }
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 != 0 {
        return Err("Invalid base64 image data".to_string());
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.chunks(4) {
        let padding = chunk.iter().filter(|&&b| b == b'=').count();
        let mut n: u32 = 0;
        for (i, &byte) in chunk.iter().enumerate() {
            let v = if byte == b'=' { 0 } else { value(byte)? };
            n |= v << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if padding < 2 {
            out.push((n >> 8) as u8);
        }
        if padding < 1 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{base64_decode, base64_encode};

    #[test]
    fn base64_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_decode("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(base64_decode("Zg==").unwrap(), b"f");
        assert!(base64_decode("!!").is_err());
    }
}

impl OllamaClient {
    /// One plain chat-model answer, used for the security analyst verdict.
    pub async fn ask_chat(
        &self,
        config: &Config,
        system: &str,
        user: &str,
    ) -> Result<String, String> {
        let url = format!("{}/api/chat", self.base_url);
        let payload = json!({
            "model": config.chat_model,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user }
            ],
            "stream": false,
            "keep_alive": "5m",
            "options": { "num_predict": 700, "num_ctx": 8192, "temperature": 0.3 }
        });
        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("Cannot reach Ollama: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Chat model error ({})", resp.status()));
        }
        let parsed: ChatChunk = resp
            .json()
            .await
            .map_err(|e| format!("Invalid chat response: {e}"))?;
        Ok(parsed.message.map(|m| m.content).unwrap_or_default())
    }
}
