use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use sysinfo::{Disks, System};
use xcap::Monitor;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RiskLevel {
    Safe,
    Risky,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolOutput {
    pub text: String,
    pub image_url: Option<String>,
}

pub fn risk_level(tool_name: &str) -> RiskLevel {
    match tool_name {
        "get_system_stats"
        | "take_screenshot"
        | "look_at_screen"
        | "list_dir"
        | "read_file"
        | "search_files"
        | "list_processes"
        | "media_control"
        | "volume_control"
        | "clipboard_read"
        | "ask_coder"
        | "remember_fact"
        | "forget_fact"
        | "web_search"
        | "set_reminder"
        | "list_reminders"
        | "cancel_reminder"
        | "annotate_screen"
        | "clear_annotations"
        | "list_ui_controls" => RiskLevel::Safe,
        _ => RiskLevel::Risky,
    }
}

/// Whether a tool must wait for the owner's approval tap. In trusted
/// full-access mode the owner has pre-approved risky PC actions, so they
/// run at once (and are still written to the actions audit log).
pub fn requires_approval(tool_name: &str, trusted_full_access: bool) -> bool {
    risk_level(tool_name) == RiskLevel::Risky && !trusted_full_access
}

pub fn summarize_action(tool_name: &str, args: &Value) -> String {
    match tool_name {
        "write_file" => format!(
            "Write file: {}",
            args.get("path").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        "delete_file" => format!(
            "Delete file: {}",
            args.get("path").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        "open_app" => format!(
            "Open app/target: {}",
            args.get("target").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        "kill_process" => format!(
            "Kill process: {}",
            args.get("target").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        "system_power" => format!(
            "System power action: {}",
            args.get("action").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        "run_command" => format!(
            "Run command: {}",
            args.get("command").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        "clipboard_write" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let preview: String = text.chars().take(80).collect();
            format!("Copy to clipboard: {preview}")
        }
        "computer_task" => format!(
            "Use your PC like a person (mouse and keyboard, up to 15 steps, 50 in trusted mode): {}",
            args.get("task").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        "security_scan" => format!(
            "Security scan (authorized target only): {}",
            args.get("target").and_then(|v| v.as_str()).unwrap_or("?")
        ),
        _ => format!("Run {tool_name} with {args}"),
    }
}

pub fn ollama_tool_schemas() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "get_system_stats",
                "description": "Get Windows PC CPU, RAM, disk space, and NVIDIA GPU stats (VRAM, temperature, utilization).",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "take_screenshot",
                "description": "Capture a screenshot of the Windows PC desktop and send the picture to the user's phone. Use only when they want the picture itself; to understand the screen yourself, use look_at_screen.",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "look_at_screen",
                "description": "Look at the Windows PC screen with your eyes (vision model) and report what is on it: open apps, windows, text, errors. Use when the user asks what is on their screen, to read something on screen, or to explain a visible error or window.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "question": { "type": "string", "description": "What to look for or answer about the screen" }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "computer_task",
                "description": "Use the Windows PC like a person: look at the screen, click, type, scroll, and press keys step by step until the task is done (max 15 steps, or 50 in trusted full-access mode). Use for multi-step screen work like opening a site and searching, filling a form the user described, navigating an app, or clicking through settings. Needs the owner's approval tap first, unless trusted full-access mode is on. Prefer instant dedicated tools (media, volume, open_app, run_command) when one fits; use computer_task when the work needs eyes and a mouse.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "task": { "type": "string", "description": "The full task to do on screen, in the user's words with all details" }
                    },
                    "required": ["task"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "annotate_screen",
                "description": "Draw a teach-mode annotation on the Windows PC screen: an amber circle and label at percent coordinates (0 to 100 across the whole desktop), shown for a few seconds. Use when the user asks how to do something, where a control is, or to show them instead of clicking for them.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "number", "description": "Horizontal percent 0 to 100" },
                        "y": { "type": "number", "description": "Vertical percent 0 to 100" },
                        "label": { "type": "string", "description": "Short label to draw next to the circle" }
                    },
                    "required": ["x", "y", "label"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "clear_annotations",
                "description": "Remove any teach-mode annotation currently drawn on the Windows PC screen.",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_ui_controls",
                "description": "List visible controls in the foreground Windows app through UI Automation: name, control type, and percent center coordinates. Use to ground clicks on real controls instead of guessing pixels.",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "security_scan",
                "description": "Authorized security checks on ONE host the user owns or is authorized to test: DNS, common open ports, HTTPS security headers, HTTP redirect, exposed file status. Use when the user asks to scan, audit, or check the security of their own site or an authorized target. Needs the owner's approval tap first, unless trusted full-access mode is on. Never use on targets the user does not own or lack authorization for.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "target": { "type": "string", "description": "Single host, e.g. example.com" },
                        "objective": { "type": "string", "description": "What the user wants checked" }
                    },
                    "required": ["target"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_dir",
                "description": "List files and folders in a directory on the Windows PC.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Directory path, e.g. C:\\Users or G:\\Midori" }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read the text contents of a file on the Windows PC (up to 32KB).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Full file path to read" }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "search_files",
                "description": "Search for files matching a name substring inside a root folder.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "root": { "type": "string", "description": "Root directory to search" },
                        "pattern": { "type": "string", "description": "Case-insensitive filename substring" }
                    },
                    "required": ["root", "pattern"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_processes",
                "description": "List top running processes on the Windows PC by memory usage.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "description": "Max processes to return (default 15)" }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "ask_coder",
                "description": "Delegate a coding, scripting, debugging, or code-generation task to the specialized qwen2.5-coder:3b model.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "task": { "type": "string", "description": "Detailed coding prompt or question" }
                    },
                    "required": ["task"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Create or overwrite a file on the Windows PC. Needs the owner's approval tap first, unless trusted full-access mode is on.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Full file path to write" },
                        "content": { "type": "string", "description": "Text content to write" }
                    },
                    "required": ["path", "content"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "delete_file",
                "description": "Delete a file on the Windows PC. Needs the owner's approval tap first, unless trusted full-access mode is on.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Full file path to delete" }
                    },
                    "required": ["path"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "open_app",
                "description": "Open an application, file, or URL on the Windows PC. Needs the owner's approval tap first, unless trusted full-access mode is on.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "target": { "type": "string", "description": "App name (e.g. notepad, calc, chrome) or path/URL" }
                    },
                    "required": ["target"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "kill_process",
                "description": "Terminate a running process by PID or name. Needs the owner's approval tap first, unless trusted full-access mode is on.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "target": { "type": "string", "description": "PID number or process name (e.g. notepad.exe)" }
                    },
                    "required": ["target"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "system_power",
                "description": "Lock, sleep, or shut down the Windows PC. Needs the owner's approval tap first, unless trusted full-access mode is on.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["lock", "sleep", "shutdown"] }
                    },
                    "required": ["action"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "media_control",
                "description": "Control music or video playback on the Windows PC with media keys: play or pause, next track, previous track, or stop.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["play_pause", "next", "previous", "stop"] }
                    },
                    "required": ["action"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "volume_control",
                "description": "Change the Windows PC volume: up, down, mute toggle, or set to an approximate level percent. Each up or down step is about 2 percent.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["up", "down", "mute", "set"] },
                        "steps": { "type": "integer", "description": "Steps for up or down, default 5 (about 10 percent)" },
                        "level": { "type": "integer", "description": "Target volume percent 0 to 100, only for set" }
                    },
                    "required": ["action"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "clipboard_read",
                "description": "Read the current text on the Windows PC clipboard.",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "clipboard_write",
                "description": "Copy text to the Windows PC clipboard so the user can paste it. Needs the owner's approval tap first, unless trusted full-access mode is on.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string", "description": "Text to copy to the clipboard" }
                    },
                    "required": ["text"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Run a Windows terminal command (cmd) on the PC and return its output. Needs the owner's approval tap first, unless trusted full-access mode is on. Prefer the dedicated safe tools when one fits. Use for things like git status, ipconfig, ping, dir, or starting a dev server check.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "The cmd command to run" },
                        "cwd": { "type": "string", "description": "Optional working directory" },
                        "timeout_secs": { "type": "integer", "description": "Optional timeout in seconds, default 30, max 120" }
                    },
                    "required": ["command"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "remember_fact",
                "description": "Save a durable fact, preference, or detail about the user into long-term memory across all chats.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "fact": { "type": "string", "description": "Concise fact to remember across chats" }
                    },
                    "required": ["fact"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "forget_fact",
                "description": "Remove a saved long-term memory by ID or matching text.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Memory ID or text to forget" }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "web_search",
                "description": "Search the web and return results with titles, snippets, and source URLs. Always cite the source URLs in your answer.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Search query" }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "set_reminder",
                "description": "Set a timer or reminder that Midori will announce and speak aloud when due.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string", "description": "What to remind the user about" },
                        "in_seconds": { "type": "integer", "description": "Seconds from now (for short timers)" },
                        "in_minutes": { "type": "integer", "description": "Minutes from now" },
                        "at_iso": { "type": "string", "description": "Optional ISO-8601 timestamp if a specific date/time was given" }
                    },
                    "required": ["text"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_reminders",
                "description": "List all active upcoming reminders and timers.",
                "parameters": { "type": "object", "properties": {}, "required": [] }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "cancel_reminder",
                "description": "Cancel an active reminder by its numeric ID.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "integer", "description": "Reminder ID from list_reminders" }
                    },
                    "required": ["id"]
                }
            }
        }
    ])
}

pub fn execute_tool(tool_name: &str, args: &Value, screenshots_dir: &Path) -> Result<ToolOutput, String> {
    match tool_name {
        "get_system_stats" => Ok(ToolOutput {
            text: get_system_stats(),
            image_url: None,
        }),
        "take_screenshot" => take_screenshot(screenshots_dir),
        // Handled in server.rs, which owns the Ollama client.
        "look_at_screen" => Err("look_at_screen is handled by the server".to_string()),
        "computer_task" => Err("computer_task is handled by the server".to_string()),
        "security_scan" => Err("security_scan is handled by the server".to_string()),
        "annotate_screen" => {
            let x = args.get("x").and_then(|v| v.as_f64()).unwrap_or(50.0);
            let y = args.get("y").and_then(|v| v.as_f64()).unwrap_or(50.0);
            let label = args
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("Here");
            let data_dir = screenshots_dir.parent().unwrap_or(screenshots_dir);
            crate::skydive::annotate(data_dir, x, y, label, 6);
            Ok(ToolOutput {
                text: format!("Annotated the screen at {x:.0},{y:.0}: {label}"),
                image_url: None,
            })
        }
        "clear_annotations" => {
            let data_dir = screenshots_dir.parent().unwrap_or(screenshots_dir);
            crate::skydive::clear_annotation(data_dir);
            Ok(ToolOutput {
                text: "Cleared screen annotations.".to_string(),
                image_url: None,
            })
        }
        "list_ui_controls" => Ok(ToolOutput {
            text: list_ui_controls(),
            image_url: None,
        }),
        "list_dir" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'path'")?;
            Ok(ToolOutput {
                text: list_dir(path)?,
                image_url: None,
            })
        }
        "read_file" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'path'")?;
            Ok(ToolOutput {
                text: read_file(path)?,
                image_url: None,
            })
        }
        "search_files" => {
            let root = args
                .get("root")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'root'")?;
            let pattern = args
                .get("pattern")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'pattern'")?;
            Ok(ToolOutput {
                text: search_files(root, pattern)?,
                image_url: None,
            })
        }
        "list_processes" => {
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(15)
                .min(40) as usize;
            Ok(ToolOutput {
                text: list_processes(limit),
                image_url: None,
            })
        }
        "write_file" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'path'")?;
            let content = args
                .get("content")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'content'")?;
            if let Some(parent) = Path::new(path).parent() {
                let _ = fs::create_dir_all(parent);
            }
            fs::write(path, content).map_err(|e| format!("Failed to write {path}: {e}"))?;
            Ok(ToolOutput {
                text: format!("Wrote {} bytes to {}", content.len(), path),
                image_url: None,
            })
        }
        "delete_file" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'path'")?;
            fs::remove_file(path).map_err(|e| format!("Failed to delete {path}: {e}"))?;
            Ok(ToolOutput {
                text: format!("Deleted {path}"),
                image_url: None,
            })
        }
        "open_app" => {
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'target'")?;
            Command::new("cmd")
                .args(["/C", "start", "", target])
                .spawn()
                .map_err(|e| format!("Failed to open {target}: {e}"))?;
            Ok(ToolOutput {
                text: format!("Launched {target}"),
                image_url: None,
            })
        }
        "kill_process" => {
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'target'")?;
            let out = if target.chars().all(|c| c.is_ascii_digit()) {
                Command::new("taskkill")
                    .args(["/PID", target, "/F"])
                    .output()
            } else {
                Command::new("taskkill")
                    .args(["/IM", target, "/F"])
                    .output()
            }
            .map_err(|e| format!("taskkill failed: {e}"))?;
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            if out.status.success() {
                Ok(ToolOutput {
                    text: stdout.trim().to_string(),
                    image_url: None,
                })
            } else {
                Err(format!("{stdout} {stderr}").trim().to_string())
            }
        }
        "system_power" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'action'")?;
            let res = match action {
                "lock" => Command::new("rundll32.exe")
                    .args(["user32.dll,LockWorkStation"])
                    .spawn(),
                "sleep" => Command::new("rundll32.exe")
                    .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                    .spawn(),
                "shutdown" => Command::new("shutdown").args(["/s", "/t", "5"]).spawn(),
                _ => return Err(format!("Unknown power action: {action}")),
            };
            res.map_err(|e| format!("Power action failed: {e}"))?;
            Ok(ToolOutput {
                text: format!("Executed system power action: {action}"),
                image_url: None,
            })
        }
        "media_control" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'action'")?;
            Ok(ToolOutput {
                text: media_control(action)?,
                image_url: None,
            })
        }
        "volume_control" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'action'")?;
            let steps = args.get("steps").and_then(|v| v.as_u64()).unwrap_or(5);
            let level = args.get("level").and_then(|v| v.as_u64());
            Ok(ToolOutput {
                text: volume_control(action, steps, level)?,
                image_url: None,
            })
        }
        "clipboard_read" => Ok(ToolOutput {
            text: clipboard_read()?,
            image_url: None,
        }),
        "clipboard_write" => {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'text'")?;
            Ok(ToolOutput {
                text: clipboard_write(text)?,
                image_url: None,
            })
        }
        "run_command" => {
            let command = args
                .get("command")
                .and_then(|v| v.as_str())
                .ok_or("Missing 'command'")?;
            let cwd = args.get("cwd").and_then(|v| v.as_str());
            let timeout = args
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(30)
                .clamp(1, 120);
            Ok(ToolOutput {
                text: run_command(command, cwd, timeout)?,
                image_url: None,
            })
        }
        _ => Err(format!("Unknown tool: {tool_name}")),
    }
}

/* ---------- PC control: media, volume, clipboard, commands ---------- */

fn hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, no console flash
    }
    cmd
}

/// Press a Windows virtual key `times` times through PowerShell keybd_event.
fn send_virtual_key(vk: u16, times: usize) -> Result<(), String> {
    let script = format!(
        "Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; \
         public class MidoriKeys {{ [DllImport(\"user32.dll\")] public static extern void \
         keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo); }}'; \
         for ($i = 0; $i -lt {times}; $i++) {{ \
         [MidoriKeys]::keybd_event({vk}, 0, 0, [UIntPtr]::Zero); \
         [MidoriKeys]::keybd_event({vk}, 0, 2, [UIntPtr]::Zero); \
         Start-Sleep -Milliseconds 30 }}"
    );
    let out = hidden_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|e| format!("Media key failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Media key failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn media_control(action: &str) -> Result<String, String> {
    // Virtual key codes: play/pause B3, next B0, previous B1, stop B2.
    let (vk, label) = match action {
        "play_pause" => (0xB3, "Play or pause sent"),
        "next" => (0xB0, "Next track sent"),
        "previous" => (0xB1, "Previous track sent"),
        "stop" => (0xB2, "Stop sent"),
        _ => return Err(format!("Unknown media action: {action}")),
    };
    send_virtual_key(vk, 1)?;
    Ok(label.to_string())
}

fn volume_control(action: &str, steps: u64, level: Option<u64>) -> Result<String, String> {
    // Virtual key codes: mute AD, volume down AE, volume up AF.
    // Each press moves Windows volume by about 2 percent.
    match action {
        "mute" => {
            send_virtual_key(0xAD, 1)?;
            Ok("Mute toggled".to_string())
        }
        "up" | "down" => {
            let steps = steps.clamp(1, 50) as usize;
            send_virtual_key(if action == "up" { 0xAF } else { 0xAE }, steps)?;
            Ok(format!(
                "Volume {action} by about {} percent",
                steps * 2
            ))
        }
        "set" => {
            let level = level.ok_or("Missing 'level' for volume set")?.min(100);
            // Walk to zero first, then up to the target. Approximate.
            send_virtual_key(0xAE, 50)?;
            let up_steps = (level / 2) as usize;
            if up_steps > 0 {
                send_virtual_key(0xAF, up_steps)?;
            }
            Ok(format!("Volume set to about {level} percent"))
        }
        _ => Err(format!("Unknown volume action: {action}")),
    }
}

fn clipboard_read() -> Result<String, String> {
    let out = hidden_command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "Get-Clipboard -Raw"])
        .output()
        .map_err(|e| format!("Clipboard read failed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Clipboard read failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    if text.trim().is_empty() {
        Ok("(clipboard is empty or does not hold text)".to_string())
    } else if text.len() > 4000 {
        let cut: String = text.chars().take(4000).collect();
        Ok(format!("{cut}\n\n...[truncated at 4000 chars]"))
    } else {
        Ok(text)
    }
}

fn clipboard_write(text: &str) -> Result<String, String> {
    // Pass the text through an environment variable, never through quoting.
    let out = hidden_command("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Set-Clipboard -Value $env:MIDORI_CLIPBOARD_TEXT",
        ])
        .env("MIDORI_CLIPBOARD_TEXT", text)
        .output()
        .map_err(|e| format!("Clipboard write failed: {e}"))?;
    if out.status.success() {
        Ok(format!("Copied {} characters to the clipboard", text.len()))
    } else {
        Err(format!(
            "Clipboard write failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn run_command(command: &str, cwd: Option<&str>, timeout_secs: u64) -> Result<String, String> {
    let mut cmd = hidden_command("cmd");
    cmd.args(["/C", command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not start command: {e}"))?;

    // Read both pipes on threads so a chatty command cannot deadlock.
    let (tx, rx) = mpsc::channel::<(bool, String)>();
    for (is_stdout, pipe) in [
        (true, child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>)),
        (false, child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>)),
    ] {
        if let Some(mut pipe) = pipe {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut buf = String::new();
                let _ = pipe.read_to_string(&mut buf);
                let _ = tx.send((is_stdout, buf));
            });
        }
    }
    drop(tx);

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("Command wait failed: {e}")),
        }
    };

    let mut stdout = String::new();
    let mut stderr = String::new();
    while let Ok((is_stdout, text)) = rx.recv_timeout(Duration::from_secs(2)) {
        if is_stdout {
            stdout = text;
        } else {
            stderr = text;
        }
        if !stdout.is_empty() && !stderr.is_empty() {
            break;
        }
    }

    let mut combined = String::new();
    match status {
        Some(s) => combined.push_str(&format!(
            "Exit code: {}\n",
            s.code().map(|c| c.to_string()).unwrap_or_else(|| "unknown".into())
        )),
        None => combined.push_str(&format!(
            "Timed out after {timeout_secs}s and was stopped.\n"
        )),
    }
    if !stdout.trim().is_empty() {
        combined.push_str(stdout.trim_end());
        combined.push('\n');
    }
    if !stderr.trim().is_empty() {
        combined.push_str("[stderr]\n");
        combined.push_str(stderr.trim_end());
        combined.push('\n');
    }
    if combined.trim().lines().count() <= 1 {
        combined.push_str("(no output)\n");
    }
    if combined.len() > 8000 {
        let cut: String = combined.chars().take(8000).collect();
        combined = format!("{cut}\n...[truncated at 8000 chars]");
    }
    Ok(combined.trim_end().to_string())
}

/// One physical input action for computer use. Coordinates are percent of
/// the whole virtual desktop (0 to 100, all monitors), so the vision
/// model never needs pixels and multi-monitor setups just work.
pub fn computer_action(
    action: &str,
    x_pct: Option<f64>,
    y_pct: Option<f64>,
    x2_pct: Option<f64>,
    y2_pct: Option<f64>,
    text: Option<&str>,
    key: Option<&str>,
    amount: Option<i64>,
) -> Result<String, String> {
    let x = x_pct.unwrap_or(50.0).clamp(0.0, 100.0);
    let y = y_pct.unwrap_or(50.0).clamp(0.0, 100.0);
    let x2 = x2_pct.unwrap_or(x).clamp(0.0, 100.0);
    let y2 = y2_pct.unwrap_or(y).clamp(0.0, 100.0);
    let header = "Add-Type -AssemblyName System.Windows.Forms; \
        Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; \
        public class MidoriInput { \
        [DllImport(\"user32.dll\")] public static extern bool SetCursorPos(int x, int y); \
        [DllImport(\"user32.dll\")] public static extern void mouse_event(uint f, int dx, int dy, int d, UIntPtr e); \
        [DllImport(\"user32.dll\")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e); }'; \
        $b = [System.Windows.Forms.SystemInformation]::VirtualScreen; \
        $px = $b.X + [int]($b.Width * XPCT / 100); $py = $b.Y + [int]($b.Height * YPCT / 100); \
        $px2 = $b.X + [int]($b.Width * X2PCT / 100); $py2 = $b.Y + [int]($b.Height * Y2PCT / 100); \
        function Move-Mouse { [MidoriInput]::SetCursorPos($px, $py) | Out-Null; Start-Sleep -Milliseconds 180 } \
        function Click-Left { [MidoriInput]::mouse_event(2,0,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 70; [MidoriInput]::mouse_event(4,0,0,0,[UIntPtr]::Zero) } \
        function Key-Down($k) { [MidoriInput]::keybd_event($k,0,0,[UIntPtr]::Zero) } \
        function Key-Up($k) { [MidoriInput]::keybd_event($k,0,2,[UIntPtr]::Zero) } \
        function Tap($k) { Key-Down $k; Start-Sleep -Milliseconds 60; Key-Up $k }";
    let header = header
        .replace("X2PCT", &format!("{x2:.2}"))
        .replace("Y2PCT", &format!("{y2:.2}"))
        .replace("XPCT", &format!("{x:.2}"))
        .replace("YPCT", &format!("{y:.2}"));

    let body = match action {
        "click" => "Move-Mouse; Click-Left".to_string(),
        "double_click" => "Move-Mouse; Click-Left; Start-Sleep -Milliseconds 120; Click-Left".to_string(),
        "right_click" => "Move-Mouse; [MidoriInput]::mouse_event(8,0,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 70; [MidoriInput]::mouse_event(16,0,0,0,[UIntPtr]::Zero)".to_string(),
        "move" => "Move-Mouse".to_string(),
        "drag" => "Move-Mouse; Start-Sleep -Milliseconds 120; \
            [MidoriInput]::mouse_event(2,0,0,0,[UIntPtr]::Zero); \
            for ($i = 1; $i -le 14; $i++) { \
            $ix = [int]($px + ($px2 - $px) * $i / 14); \
            $iy = [int]($py + ($py2 - $py) * $i / 14); \
            [MidoriInput]::SetCursorPos($ix, $iy) | Out-Null; \
            Start-Sleep -Milliseconds 35 }; \
            Start-Sleep -Milliseconds 120; \
            [MidoriInput]::mouse_event(4,0,0,0,[UIntPtr]::Zero)"
            .to_string(),
        "scroll" => {
            let delta = amount.unwrap_or(-5).clamp(-20, 20) * 120;
            format!("Move-Mouse; [MidoriInput]::mouse_event(2048,0,0,{delta},[UIntPtr]::Zero)")
        }
        "type" => {
            // Paste through the clipboard, then restore what was there.
            "Move-Mouse; Click-Left; Start-Sleep -Milliseconds 150; \
             $old = Get-Clipboard -Raw -ErrorAction SilentlyContinue; \
             Set-Clipboard -Value $env:MIDORI_TYPE_TEXT; \
             Key-Down 17; Tap 86; Key-Up 17; Start-Sleep -Milliseconds 200; \
             if ($null -ne $old) { Set-Clipboard -Value $old }"
                .to_string()
        }
        "key" | "press" | "hotkey" => {
            let combo = key.unwrap_or("enter").to_lowercase();
            let mut parts: Vec<&str> = combo.split('+').map(|p| p.trim()).collect();
            let main = parts.pop().unwrap_or("enter");
            let vk = |name: &str| -> Option<u16> {
                Some(match name {
                    "enter" | "return" => 0x0D,
                    "tab" => 0x09,
                    "esc" | "escape" => 0x1B,
                    "space" => 0x20,
                    "backspace" => 0x08,
                    "delete" | "del" => 0x2E,
                    "home" => 0x24,
                    "end" => 0x23,
                    "pageup" => 0x21,
                    "pagedown" => 0x22,
                    "up" => 0x26,
                    "down" => 0x28,
                    "left" => 0x25,
                    "right" => 0x27,
                    "win" | "windows" => 0x5B,
                    "f5" => 0x74,
                    single if single.len() == 1 => {
                        single.chars().next().unwrap().to_ascii_uppercase() as u16
                    }
                    _ => return None,
                })
            };
            let main_vk = vk(main).ok_or_else(|| format!("Unknown key: {main}"))?;
            let mut script = String::new();
            let mut mods: Vec<u16> = Vec::new();
            for part in parts {
                let code = match part {
                    "ctrl" | "control" => 0x11,
                    "alt" => 0x12,
                    "shift" => 0x10,
                    "win" | "windows" => 0x5B,
                    _ => return Err(format!("Unknown modifier: {part}")),
                };
                mods.push(code);
                script.push_str(&format!("Key-Down {code}; "));
            }
            script.push_str(&format!("Tap {main_vk}; "));
            for code in mods.iter().rev() {
                script.push_str(&format!("Key-Up {code}; "));
            }
            script
        }
        "wait" => "Start-Sleep -Milliseconds 1200".to_string(),
        _ => return Err(format!("Unknown computer action: {action}")),
    };

    let script = format!("{header}; {body}");
    let mut cmd = hidden_command("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    if let Some(t) = text {
        cmd.env("MIDORI_TYPE_TEXT", t);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Computer action failed: {e}"))?;
    if out.status.success() {
        Ok(format!("Did {action}"))
    } else {
        Err(format!(
            "Computer action failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn get_system_stats() -> String {
    let mut sys = System::new_all();
    sys.refresh_all();
    std::thread::sleep(std::time::Duration::from_millis(150));
    sys.refresh_cpu_usage();

    let cpu = sys.global_cpu_usage();
    let total_ram_gb = sys.total_memory() as f64 / 1_073_741_824.0;
    let used_ram_gb = sys.used_memory() as f64 / 1_073_741_824.0;

    let disks = Disks::new_with_refreshed_list();
    let mut disk_lines = Vec::new();
    for d in disks.list() {
        let free = d.available_space() as f64 / 1_073_741_824.0;
        let total = d.total_space() as f64 / 1_073_741_824.0;
        disk_lines.push(format!(
            "{} {:.1}/{:.1} GB free",
            d.mount_point().display(),
            free,
            total
        ));
    }

    let gpu_info = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,temperature.gpu,utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let parts: Vec<&str> = s.split(',').map(|p| p.trim()).collect();
            if parts.len() >= 5 {
                format!(
                    "{} | {}°C | {}% load | {}/{} MB VRAM",
                    parts[0], parts[1], parts[2], parts[3], parts[4]
                )
            } else {
                s
            }
        })
        .unwrap_or_else(|| "nvidia-smi unavailable".to_string());

    format!(
        "CPU: {:.1}%\nRAM: {:.1} / {:.1} GB\nGPU: {}\nDisks: {}",
        cpu,
        used_ram_gb,
        total_ram_gb,
        gpu_info,
        disk_lines.join(" | ")
    )
}

/// Capture the whole virtual desktop. With several monitors the frames
/// are stitched into one canvas at their real offsets, matching the
/// percent coordinates computer_action uses. Any stitching problem
/// falls back to the primary monitor alone.
fn capture_desktop() -> Result<image::RgbaImage, String> {
    let monitors = Monitor::all().map_err(|e| format!("Monitor enumeration failed: {e}"))?;
    if monitors.len() > 1 {
        if let Ok(stitched) = stitch_monitors(&monitors) {
            return Ok(stitched);
        }
    }
    let primary = monitors
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| Monitor::all().ok()?.into_iter().next())
        .ok_or("No monitor found")?;
    primary
        .capture_image()
        .map_err(|e| format!("Capture failed: {e}"))
}

fn stitch_monitors(monitors: &[Monitor]) -> Result<image::RgbaImage, String> {
    let mut frames = Vec::new();
    let (mut min_x, mut min_y) = (i32::MAX, i32::MAX);
    let (mut max_x, mut max_y) = (i32::MIN, i32::MIN);
    for monitor in monitors {
        let x = monitor.x().map_err(|e| e.to_string())?;
        let y = monitor.y().map_err(|e| e.to_string())?;
        let w = monitor.width().map_err(|e| e.to_string())? as i32;
        let h = monitor.height().map_err(|e| e.to_string())? as i32;
        let frame = monitor.capture_image().map_err(|e| e.to_string())?;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + w);
        max_y = max_y.max(y + h);
        frames.push((x, y, frame));
    }
    let width = (max_x - min_x).max(1) as u32;
    let height = (max_y - min_y).max(1) as u32;
    let mut canvas = image::RgbaImage::new(width, height);
    for (x, y, frame) in frames {
        image::imageops::overlay(
            &mut canvas,
            &frame,
            (x - min_x) as i64,
            (y - min_y) as i64,
        );
    }
    Ok(canvas)
}

fn take_screenshot(screenshots_dir: &Path) -> Result<ToolOutput, String> {
    let image = capture_desktop()?;
    let filename = format!("{}.png", uuid::Uuid::new_v4());
    let out_path = screenshots_dir.join(&filename);
    image
        .save(&out_path)
        .map_err(|e| format!("Save screenshot failed: {e}"))?;
    Ok(ToolOutput {
        text: format!("Captured desktop screenshot ({}x{}).", image.width(), image.height()),
        image_url: Some(format!("/screenshots/{filename}")),
    })
}

/// Visible controls in the foreground window through Windows UI
/// Automation, with percent centers on the virtual desktop. This is
/// the grounding layer: real control names and positions instead of
/// pixel guessing. Defensive by design, every failure returns text.
pub fn list_ui_controls() -> String {
    let script = r#"
try {
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public class MidoriFg { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); }'
$handle = [MidoriFg]::GetForegroundWindow()
$root = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
if ($null -eq $root) { Write-Output 'UI controls unavailable: no foreground window'; exit }
$vs = [System.Windows.Forms.SystemInformation]::VirtualScreen
$cond = [System.Windows.Automation.Condition]::TrueCondition
$elements = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
$seen = New-Object 'System.Collections.Generic.HashSet[string]'
$count = 0
$scanned = 0
foreach ($el in $elements) {
    $scanned++
    if ($count -ge 40 -or $scanned -gt 800) { break }
    try {
        $name = $el.Current.Name
        if ([string]::IsNullOrWhiteSpace($name)) { continue }
        if ($el.Current.IsOffscreen) { continue }
        $rect = $el.Current.BoundingRectangle
        if ($rect.Width -le 2 -or $rect.Height -le 2) { continue }
        $type = $el.Current.ControlType.ProgrammaticName -replace '^ControlType\.', ''
        $cx = [int](($rect.X + $rect.Width / 2 - $vs.X) * 100 / $vs.Width)
        $cy = [int](($rect.Y + $rect.Height / 2 - $vs.Y) * 100 / $vs.Height)
        if ($cx -lt 0 -or $cx -gt 100 -or $cy -lt 0 -or $cy -gt 100) { continue }
        $clean = ($name -replace '\s+', ' ').Trim()
        if ($clean.Length -gt 60) { $clean = $clean.Substring(0, 60) }
        $key = "$type|$clean|$cx|$cy"
        if (-not $seen.Add($key)) { continue }
        Write-Output ("- {0} `"{1}`" at {2},{3}" -f $type, $clean, $cx, $cy)
        $count++
    } catch { continue }
}
if ($count -eq 0) { Write-Output 'No named UI controls found in the foreground window.' }
} catch {
    Write-Output ("UI controls unavailable: " + $_.Exception.Message)
}
"#;
    let mut cmd = hidden_command("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return format!("UI controls unavailable: {e}"),
    };
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(mut pipe) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = pipe.read_to_string(&mut buf);
            let _ = tx.send(buf);
        });
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return "UI controls unavailable: lookup timed out.".to_string();
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(e) => return format!("UI controls unavailable: {e}"),
        }
    }
    let out = rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    let text = out.trim().to_string();
    if text.is_empty() {
        "No named UI controls found in the foreground window.".to_string()
    } else {
        text
    }
}

fn list_dir(path: &str) -> Result<String, String> {
    let entries = fs::read_dir(path).map_err(|e| format!("Cannot read {path}: {e}"))?;
    let mut lines = Vec::new();
    for entry in entries.take(100).flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let meta = entry.metadata().ok();
        let kind = if meta.as_ref().map(|m| m.is_dir()).unwrap_or(false) {
            "[DIR]"
        } else {
            "[FILE]"
        };
        let size = meta.map(|m| m.len()).unwrap_or(0);
        lines.push(format!("{kind} {name} ({size} B)"));
    }
    if lines.is_empty() {
        Ok("(empty directory)".to_string())
    } else {
        Ok(lines.join("\n"))
    }
}

fn read_file(path: &str) -> Result<String, String> {
    let content = fs::read_to_string(path).map_err(|e| format!("Cannot read {path}: {e}"))?;
    const MAX_BYTES: usize = 32_768;
    if content.len() > MAX_BYTES {
        let truncated: String = content.chars().take(MAX_BYTES).collect();
        Ok(format!("{truncated}\n\n...[truncated at 32KB]"))
    } else {
        Ok(content)
    }
}

fn search_files(root: &str, pattern: &str) -> Result<String, String> {
    let pat = pattern.to_lowercase();
    let mut matches = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(PathBuf::from(root), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 || matches.len() >= 40 {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.contains(&pat) {
                matches.push(p.display().to_string());
                if matches.len() >= 40 {
                    break;
                }
            }
            if p.is_dir() && !name.starts_with('.') && name != "node_modules" && name != "target" {
                stack.push((p, depth + 1));
            }
        }
    }

    if matches.is_empty() {
        Ok(format!("No files matching '{pattern}' in {root}"))
    } else {
        Ok(matches.join("\n"))
    }
}

fn list_processes(limit: usize) -> String {
    let mut sys = System::new_all();
    sys.refresh_all();
    let mut procs: Vec<_> = sys.processes().values().collect();
    procs.sort_by(|a, b| b.memory().cmp(&a.memory()));

    procs
        .into_iter()
        .take(limit)
        .map(|p| {
            format!(
                "PID {} | {} | {:.1} MB",
                p.pid(),
                p.name().to_string_lossy(),
                p.memory() as f64 / 1_048_576.0
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_risk_levels() {
        assert_eq!(risk_level("get_system_stats"), RiskLevel::Safe);
        assert_eq!(risk_level("take_screenshot"), RiskLevel::Safe);
        assert_eq!(risk_level("look_at_screen"), RiskLevel::Safe);
        assert_eq!(risk_level("computer_task"), RiskLevel::Risky);
        assert_eq!(risk_level("read_file"), RiskLevel::Safe);
        assert_eq!(risk_level("write_file"), RiskLevel::Risky);
        assert_eq!(risk_level("delete_file"), RiskLevel::Risky);
        assert_eq!(risk_level("kill_process"), RiskLevel::Risky);
        assert_eq!(risk_level("media_control"), RiskLevel::Safe);
        assert_eq!(risk_level("volume_control"), RiskLevel::Safe);
        assert_eq!(risk_level("clipboard_read"), RiskLevel::Safe);
        assert_eq!(risk_level("clipboard_write"), RiskLevel::Risky);
        assert_eq!(risk_level("run_command"), RiskLevel::Risky);
        // Trusted full-access pre-approves risky tools, safe tools never wait.
        assert!(requires_approval("run_command", false));
        assert!(!requires_approval("run_command", true));
        assert!(!requires_approval("computer_task", true));
        assert!(!requires_approval("take_screenshot", false));
        assert_eq!(risk_level("annotate_screen"), RiskLevel::Safe);
        assert_eq!(risk_level("list_ui_controls"), RiskLevel::Safe);
    }

    #[test]
    fn test_system_stats_non_empty() {
        let stats = get_system_stats();
        assert!(stats.contains("CPU:"));
        assert!(stats.contains("RAM:"));
    }
}

/* ---------- Security mode: authorized recon and exposure checks ---------- */

pub fn clean_target(raw: &str) -> Option<String> {
    let mut host = raw.trim().to_lowercase();
    for prefix in ["https://", "http://"] {
        if let Some(rest) = host.strip_prefix(prefix) {
            host = rest.to_string();
        }
    }
    host = host
        .split('/')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('.')
        .to_string();
    if host.is_empty()
        || host.contains(' ')
        || !(host.contains('.') || host == "localhost")
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    Some(host)
}

fn curl_headers(url: &str) -> String {
    let out = hidden_command("curl")
        .args(["-sIL", "--max-redirs", "5", "-m", "10", "-A", "Midori-Security/1.0", url])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
        Err(_) => String::new(),
    }
}

fn curl_status(url: &str) -> String {
    let out = hidden_command("curl")
        .args([
            "-sL",
            "--max-redirs",
            "5",
            "-o",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
            "-w",
            "%{http_code}",
            "-m",
            "6",
            "-A",
            "Midori-Security/1.0",
            url,
        ])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => "000".to_string(),
    }
}

/// Native authorized checks against ONE host: DNS, common ports, HTTP
/// security headers, and exposed-file status. No exploitation, no brute
/// force, no credential attacks, and response bodies of sensitive paths
/// are never downloaded.
pub fn security_scan_native(host: &str) -> String {
    use std::net::{TcpStream, ToSocketAddrs};

    let mut findings: Vec<(String, String, String)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    // DNS
    let ips: Vec<String> = format!("{host}:443")
        .to_socket_addrs()
        .map(|addrs| {
            let mut v: Vec<String> = addrs.map(|a| a.ip().to_string()).collect();
            v.sort();
            v.dedup();
            v
        })
        .unwrap_or_default();
    if ips.is_empty() {
        findings.push((
            "Info".into(),
            "DNS did not resolve".into(),
            format!("{host} returned no addresses from this PC."),
        ));
    } else {
        notes.push(format!("DNS: {}", ips.join(", ")));
    }

    // Common ports, parallel connect checks
    let ports: [(u16, &str); 16] = [
        (21, "FTP"),
        (22, "SSH"),
        (23, "Telnet"),
        (25, "SMTP"),
        (53, "DNS"),
        (80, "HTTP"),
        (110, "POP3"),
        (143, "IMAP"),
        (443, "HTTPS"),
        (445, "SMB"),
        (3306, "MySQL"),
        (3389, "RDP"),
        (5432, "PostgreSQL"),
        (6379, "Redis"),
        (8080, "HTTP alt"),
        (27017, "MongoDB"),
    ];
    let mut handles = Vec::new();
    for (port, name) in ports {
        let host_owned = host.to_string();
        handles.push(std::thread::spawn(move || {
            let open = format!("{host_owned}:{port}")
                .to_socket_addrs()
                .ok()
                .and_then(|mut addrs| addrs.next())
                .map(|addr| {
                    TcpStream::connect_timeout(&addr, Duration::from_millis(1400)).is_ok()
                })
                .unwrap_or(false);
            (port, name, open)
        }));
    }
    let mut open_ports: Vec<String> = Vec::new();
    for handle in handles {
        if let Ok((port, name, true)) = handle.join() {
            open_ports.push(format!("{port} {name}"));
            let severity = match port {
                23 | 445 | 6379 | 27017 => Some("High"),
                21 | 3306 | 3389 | 5432 => Some("Medium"),
                _ => None,
            };
            if let Some(sev) = severity {
                findings.push((
                    sev.into(),
                    format!("Sensitive port open: {port} {name}"),
                    "Confirm this is intentional, firewalled, and patched. Databases and remote access should rarely face the internet.".into(),
                ));
            }
        }
    }
    notes.push(format!(
        "Open ports: {}",
        if open_ports.is_empty() {
            "none of the common 16".to_string()
        } else {
            open_ports.join(", ")
        }
    ));

    // HTTPS headers, final block after any redirects (apex to www etc.)
    let raw_headers = curl_headers(&format!("https://{host}/"));
    let headers = raw_headers
        .split("\r\n\r\n")
        .filter(|block| block.trim_start().to_lowercase().starts_with("http/"))
        .last()
        .unwrap_or("")
        .to_string();
    let lower = headers.to_lowercase();
    if headers.is_empty() {
        findings.push((
            "Medium".into(),
            "HTTPS did not answer".into(),
            "No headers returned on https. Check TLS setup and redirects.".into(),
        ));
    } else {
        let status_line = headers.lines().next().unwrap_or("").trim().to_string();
        notes.push(format!("HTTPS: {status_line}"));
        for line in headers.lines() {
            let l = line.to_lowercase();
            if l.starts_with("server:") || l.starts_with("x-powered-by:") {
                notes.push(format!("Fingerprint: {}", line.trim()));
                findings.push((
                    "Low".into(),
                    "Version fingerprint header".into(),
                    format!("{} reveals stack details. Consider removing it.", line.trim()),
                ));
            }
        }
        let checks: [(&str, &str, &str); 6] = [
            ("strict-transport-security", "HSTS missing", "Add Strict-Transport-Security so browsers never downgrade to HTTP."),
            ("content-security-policy", "CSP missing", "Add a Content-Security-Policy to limit script injection impact."),
            ("x-frame-options", "Clickjacking header missing", "Add X-Frame-Options or CSP frame-ancestors."),
            ("x-content-type-options", "MIME sniffing header missing", "Add X-Content-Type-Options: nosniff."),
            ("referrer-policy", "Referrer-Policy missing", "Add a Referrer-Policy to limit URL leakage."),
            ("permissions-policy", "Permissions-Policy missing", "Add a Permissions-Policy for camera, mic, and location."),
        ];
        for (header, title, fix) in checks {
            if !lower.contains(header) {
                let sev = if header == "strict-transport-security" || header == "content-security-policy" {
                    "Medium"
                } else {
                    "Low"
                };
                findings.push((sev.into(), title.into(), fix.into()));
            }
        }
        if lower.contains("access-control-allow-origin: *") {
            findings.push((
                "Medium".into(),
                "CORS allows any origin".into(),
                "Access-Control-Allow-Origin: * on the homepage. Confirm no authenticated API inherits this.".into(),
            ));
        }
    }

    // HTTP should redirect to HTTPS
    let http_headers = curl_headers(&format!("http://{host}/")).to_lowercase();
    if !http_headers.is_empty()
        && http_headers.contains("200")
        && !http_headers.contains("location: https://")
    {
        findings.push((
            "Medium".into(),
            "HTTP serves content without HTTPS redirect".into(),
            "Plain HTTP returned success. Redirect all HTTP to HTTPS.".into(),
        ));
    }

    // Exposed paths: status only, bodies never downloaded
    for (path, sev, title) in [
        ("/.env", "Critical", "Environment file exposed"),
        ("/.git/HEAD", "Critical", "Git repository exposed"),
        ("/wp-config.php.bak", "High", "Config backup exposed"),
        ("/backup.zip", "High", "Backup archive exposed"),
        ("/admin", "Info", "Admin path answers"),
        ("/login", "Info", "Login path answers"),
        ("/robots.txt", "Info", "robots.txt present"),
    ] {
        let code = curl_status(&format!("https://{host}{path}"));
        if code == "200" {
            findings.push((
                sev.into(),
                format!("{title}: {path}"),
                if sev == "Critical" || sev == "High" {
                    "This returned HTTP 200. Block it at the server now and rotate any secrets it may contain.".into()
                } else {
                    "Noted for the attack surface map. Confirm it is hardened and rate limited.".into()
                },
            ));
        }
    }

    let order = |sev: &str| match sev {
        "Critical" => 0,
        "High" => 1,
        "Medium" => 2,
        "Low" => 3,
        _ => 4,
    };
    findings.sort_by_key(|f| order(&f.0));

    let mut report = format!("## Security scan: {host}\n\n");
    for note in &notes {
        report.push_str(&format!("- {note}\n"));
    }
    report.push_str("\n### Findings\n\n");
    if findings.is_empty() {
        report.push_str("No findings from the native checks. Clean surface.\n");
    } else {
        for (sev, title, detail) in &findings {
            report.push_str(&format!("- **[{sev}] {title}** {detail}\n"));
        }
    }
    report
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_ddg_href(raw: &str) -> String {
    let href = raw.replace("&amp;", "&");
    if let Some(idx) = href.find("uddg=") {
        let encoded = &href[idx + 5..];
        let end = encoded.find('&').unwrap_or(encoded.len());
        return percent_decode(&encoded[..end]);
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    href
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Ok(hi), Ok(lo)) = (
                u8::from_str_radix(&s[i + 1..i + 2], 16),
                u8::from_str_radix(&s[i + 2..i + 3], 16),
            ) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn parse_ddg_html(html: &str) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("class=\"result__a\"") {
        let after = &rest[pos..];
        let href = after
            .find("href=\"")
            .and_then(|h| {
                let s = &after[h + 6..];
                s.find('"').map(|e| decode_ddg_href(&s[..e]))
            })
            .unwrap_or_default();
        let title = after
            .find('>')
            .and_then(|gt| {
                let s = &after[gt + 1..];
                s.find("</a>").map(|end| strip_html_tags(&s[..end]))
            })
            .unwrap_or_default();

        let next_pos = after[1..].find("class=\"result__a\"").map(|p| p + 1);
        let block = next_pos.map(|n| &after[..n]).unwrap_or(after);
        let snippet = block
            .find("class=\"result__snippet\"")
            .and_then(|sp| {
                let s = &block[sp..];
                s.find('>').and_then(|gt| {
                    let inner = &s[gt + 1..];
                    inner
                        .find("</a>")
                        .or_else(|| inner.find("</div>"))
                        .map(|end| strip_html_tags(&inner[..end]))
                })
            })
            .unwrap_or_default();

        if !title.is_empty() && href.starts_with("http") {
            results.push((title, href, snippet));
            if results.len() >= 5 {
                break;
            }
        }
        match next_pos {
            Some(n) => rest = &after[n..],
            None => break,
        }
    }
    results
}

pub async fn web_search_async(query: &str) -> String {
    let q = query.trim();
    if q.is_empty() {
        return "Search query was empty.".to_string();
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .build()
    {
        Ok(c) => c,
        Err(e) => return format!("Web search client error: {e}"),
    };

    let resp = client
        .get("https://html.duckduckgo.com/html/")
        .query(&[("q", q)])
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => {
            let body = r.text().await.unwrap_or_default();
            let results = parse_ddg_html(&body);
            if results.is_empty() {
                format!("No web results found for \"{q}\".")
            } else {
                let mut out = format!("Web search results for \"{q}\":\n\n");
                for (i, (title, url, snippet)) in results.iter().enumerate() {
                    out.push_str(&format!("[{}] {}\nSource: {}\n", i + 1, title, url));
                    if !snippet.is_empty() {
                        out.push_str(&format!("Summary: {snippet}\n"));
                    }
                    out.push('\n');
                }
                out
            }
        }
        Ok(r) => format!("Web search returned HTTP {}.", r.status()),
        Err(e) => format!("Web search failed: {e}"),
    }
}

#[cfg(test)]
mod security_tests {
    use super::{clean_target, parse_ddg_html};

    #[test]
    fn cleans_and_rejects_targets() {
        assert_eq!(clean_target("https://Example.com/path?x=1").as_deref(), Some("example.com"));
        assert_eq!(clean_target("mumer.info").as_deref(), Some("mumer.info"));
        assert_eq!(clean_target("not a host"), None);
        assert_eq!(clean_target(""), None);
    }

    #[test]
    fn parses_ddg_results() {
        let sample = r##"
          <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Frust-lang.org%2F&amp;rut=1">Rust <b>Lang</b></a>
          <a class="result__snippet" href="#">Systems programming language.</a>
        "##;
        let parsed = parse_ddg_html(sample);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, "Rust Lang");
        assert_eq!(parsed[0].1, "https://rust-lang.org/");
        assert_eq!(parsed[0].2, "Systems programming language.");
    }
}
