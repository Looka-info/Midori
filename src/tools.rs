use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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
        | "list_dir"
        | "read_file"
        | "search_files"
        | "list_processes"
        | "ask_coder" => RiskLevel::Safe,
        _ => RiskLevel::Risky,
    }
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
                "description": "Capture a screenshot of the Windows PC desktop and send it to the user's phone.",
                "parameters": { "type": "object", "properties": {}, "required": [] }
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
                "description": "Create or overwrite a file on the Windows PC. Requires user approval on phone.",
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
                "description": "Delete a file on the Windows PC. Requires user approval on phone.",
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
                "description": "Open an application, file, or URL on the Windows PC. Requires user approval on phone.",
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
                "description": "Terminate a running process by PID or name. Requires user approval on phone.",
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
                "description": "Lock, sleep, or shut down the Windows PC. Requires user approval on phone.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["lock", "sleep", "shutdown"] }
                    },
                    "required": ["action"]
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
        _ => Err(format!("Unknown tool: {tool_name}")),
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

fn take_screenshot(screenshots_dir: &Path) -> Result<ToolOutput, String> {
    let monitors = Monitor::all().map_err(|e| format!("Monitor enumeration failed: {e}"))?;
    let primary = monitors
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| Monitor::all().ok()?.into_iter().next())
        .ok_or("No monitor found")?;

    let image = primary
        .capture_image()
        .map_err(|e| format!("Capture failed: {e}"))?;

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
        assert_eq!(risk_level("read_file"), RiskLevel::Safe);
        assert_eq!(risk_level("write_file"), RiskLevel::Risky);
        assert_eq!(risk_level("delete_file"), RiskLevel::Risky);
        assert_eq!(risk_level("kill_process"), RiskLevel::Risky);
    }

    #[test]
    fn test_system_stats_non_empty() {
        let stats = get_system_stats();
        assert!(stats.contains("CPU:"));
        assert!(stats.contains("RAM:"));
    }
}
