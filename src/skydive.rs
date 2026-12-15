//! Skydive-style computer-use session support: shared control state
//! (stop + steering), speed modes, frame change detection, sensitive
//! action classification, native cursor / Escape watching, and the
//! on-screen overlay (session banner + teach annotations).
//!
//! The overlay is a hidden PowerShell WinForms process: click-through,
//! topmost, and closed by writing a stop file in the data directory.
//! Text and coordinates travel through environment variables so user
//! text can never break the script through quoting.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/* ---------- Speed modes ---------- */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkydiveSpeed {
    Default,
    Fastest,
}

impl SkydiveSpeed {
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("fastest" | "fast") => SkydiveSpeed::Fastest,
            _ => SkydiveSpeed::Default,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            SkydiveSpeed::Default => "default",
            SkydiveSpeed::Fastest => "fastest",
        }
    }

    /// Pause after each action so the app on screen can react.
    pub fn settle_ms(&self) -> u64 {
        match self {
            SkydiveSpeed::Default => 600,
            SkydiveSpeed::Fastest => 250,
        }
    }

    /// Width the frame is resized to before the vision model sees it.
    /// Smaller frames are faster to process on a 6 GB GPU.
    pub fn vision_max_width(&self) -> u32 {
        match self {
            SkydiveSpeed::Default => 1280,
            SkydiveSpeed::Fastest => 960,
        }
    }
}

/* ---------- Shared session control ---------- */

struct ControlInner {
    active: bool,
    stop_requested: bool,
    steer: VecDeque<String>,
    session_id: Option<String>,
}

/// One computer-use session at a time. The WebSocket handler pushes
/// steering notes and stop requests here while the session loop runs
/// in its own task, which is what makes mid-task steering possible.
pub struct SkydiveControl {
    inner: Mutex<ControlInner>,
}

impl SkydiveControl {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ControlInner {
                active: false,
                stop_requested: false,
                steer: VecDeque::new(),
                session_id: None,
            }),
        }
    }

    /// Claim the session slot. Returns false when a session is already
    /// running, so two loops never fight over the mouse.
    pub fn begin(&self, session_id: &str) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if inner.active {
            return false;
        }
        inner.active = true;
        inner.stop_requested = false;
        inner.steer.clear();
        inner.session_id = Some(session_id.to_string());
        true
    }

    pub fn finish(&self, session_id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if inner.session_id.as_deref() == Some(session_id) {
            inner.active = false;
            inner.stop_requested = false;
            inner.steer.clear();
            inner.session_id = None;
        }
    }

    pub fn is_active(&self) -> bool {
        self.inner.lock().unwrap().active
    }

    pub fn is_session(&self, session_id: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.active && inner.session_id.as_deref() == Some(session_id)
    }

    pub fn request_stop(&self) {
        self.inner.lock().unwrap().stop_requested = true;
    }

    pub fn stop_requested(&self) -> bool {
        self.inner.lock().unwrap().stop_requested
    }

    /// Queue a steering note from the owner. Returns false when no
    /// session is running to receive it.
    pub fn push_steer(&self, text: &str) -> bool {
        let clean = text.trim();
        if clean.is_empty() {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        if !inner.active {
            return false;
        }
        inner.steer.push_back(clean.to_string());
        true
    }

    pub fn drain_steer(&self) -> Vec<String> {
        self.inner.lock().unwrap().steer.drain(..).collect()
    }

    pub fn has_steer(&self) -> bool {
        !self.inner.lock().unwrap().steer.is_empty()
    }
}

impl Default for SkydiveControl {
    fn default() -> Self {
        Self::new()
    }
}

/* ---------- Frame change detection ---------- */

/// Sampled FNV-1a hash of a frame. Sampling keeps this cheap on a
/// multi-megabyte PNG while still noticing real screen changes.
pub fn frame_signature(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let step = (bytes.len() / 4096).max(1);
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        i += step;
    }
    hash ^ (bytes.len() as u64)
}

/* ---------- Sensitive action classification ---------- */

/// Actions that get a cancellable safety countdown before they run,
/// even in trusted full-access mode. Skydive pauses before sending a
/// message or permanently deleting files; Midori does the same.
pub fn is_sensitive_action(action: &str, reason: &str, text: Option<&str>) -> bool {
    if matches!(action, "done" | "fail" | "annotate" | "zoom" | "wait" | "move") {
        return false;
    }
    let haystack = format!("{} {}", reason, text.unwrap_or("")).to_ascii_lowercase();
    [
        "send",
        "submit",
        "delete",
        "remove permanently",
        "permanently delete",
        "pay now",
        "payment",
        "purchase",
        "checkout",
        "password",
        "captcha",
        "transfer money",
        "shut down",
        "shutdown",
    ]
    .iter()
    .any(|kw| haystack.contains(kw))
}

/* ---------- Native cursor and Escape key ---------- */

#[cfg(windows)]
pub fn cursor_pos() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut point) };
    if ok != 0 {
        Some((point.x, point.y))
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn cursor_pos() -> Option<(i32, i32)> {
    None
}

#[cfg(windows)]
fn escape_pressed() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // VK_ESCAPE = 0x1B. High bit set means the key is currently down.
    (unsafe { GetAsyncKeyState(0x1B) } as u16 & 0x8000) != 0
}

#[cfg(not(windows))]
fn escape_pressed() -> bool {
    false
}

/// Watch for Escape pressed twice within 800 ms, Skydive's stop
/// gesture. Runs on its own thread and exits when the session ends.
pub fn spawn_escape_watcher(control: Arc<SkydiveControl>, session_id: String) {
    std::thread::spawn(move || {
        let mut was_down = false;
        let mut first_press: Option<Instant> = None;
        while control.is_session(&session_id) && !control.stop_requested() {
            let down = escape_pressed();
            if down && !was_down {
                let now = Instant::now();
                match first_press {
                    Some(first) if now.duration_since(first) <= Duration::from_millis(800) => {
                        control.request_stop();
                        return;
                    }
                    _ => first_press = Some(now),
                }
            }
            was_down = down;
            std::thread::sleep(Duration::from_millis(40));
        }
    });
}

/* ---------- On-screen overlay (PowerShell WinForms) ---------- */

fn banner_stop_path(data_dir: &Path) -> PathBuf {
    data_dir.join("skydive-banner.stop")
}

fn annotate_stop_path(data_dir: &Path) -> PathBuf {
    data_dir.join("skydive-annotate.stop")
}

#[cfg(windows)]
fn spawn_overlay(script: &str, envs: &[(&str, String)]) {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        script,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let _ = cmd.spawn();
}

#[cfg(not(windows))]
fn spawn_overlay(_script: &str, _envs: &[(&str, String)]) {}

const OVERLAY_PREAMBLE: &str = r#"
try {
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Windows.Forms;
public class MidoriOverlayForm : Form {
    protected override CreateParams CreateParams {
        get {
            CreateParams cp = base.CreateParams;
            cp.ExStyle |= 0x20;    // WS_EX_TRANSPARENT: clicks pass through
            cp.ExStyle |= 0x80000; // WS_EX_LAYERED
            cp.ExStyle |= 0x8;     // WS_EX_TOPMOST
            return cp;
        }
    }
    protected override bool ShowWithoutActivation { get { return true; } }
}
"@
"#;

/// Session banner at the top center of the screen while Midori is
/// driving. Click-through, so it never blocks the owner's mouse.
pub fn show_session_banner(data_dir: &Path, text: &str) {
    let stop = banner_stop_path(data_dir);
    let _ = std::fs::remove_file(&stop);
    let script = format!(
        r#"{OVERLAY_PREAMBLE}
$vs = [System.Windows.Forms.SystemInformation]::VirtualScreen
$form = New-Object MidoriOverlayForm
$form.FormBorderStyle = 'None'
$form.ShowInTaskbar = $false
$form.TopMost = $true
$form.BackColor = [System.Drawing.Color]::FromArgb(24, 18, 4)
$form.Width = 620
$form.Height = 46
$form.Left = $vs.X + [int](($vs.Width - 620) / 2)
$form.Top = $vs.Y + 14
$label = New-Object System.Windows.Forms.Label
$label.Text = $env:MIDORI_OVERLAY_TEXT
$label.ForeColor = [System.Drawing.Color]::FromArgb(251, 191, 36)
$label.Font = New-Object System.Drawing.Font('Segoe UI', 11, [System.Drawing.FontStyle]::Bold)
$label.TextAlign = 'MiddleCenter'
$label.Dock = 'Fill'
$form.Controls.Add($label)
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 250
$started = Get-Date
$timer.Add_Tick({{
    if ((Test-Path $env:MIDORI_OVERLAY_STOP) -or ((Get-Date) - $started).TotalMinutes -gt 30) {{
        $timer.Stop(); $form.Close()
    }}
}})
$timer.Start()
[System.Windows.Forms.Application]::Run($form)
}} catch {{ }}
"#
    );
    spawn_overlay(
        &script,
        &[
            ("MIDORI_OVERLAY_TEXT", text.to_string()),
            ("MIDORI_OVERLAY_STOP", stop.to_string_lossy().to_string()),
        ],
    );
}

/// Teach-mode annotation: a circle and label at percent coordinates
/// over the whole virtual desktop, auto-closing after `seconds`.
pub fn annotate(data_dir: &Path, x_pct: f64, y_pct: f64, label: &str, seconds: u64) {
    let stop = annotate_stop_path(data_dir);
    let _ = std::fs::remove_file(&stop);
    let script = format!(
        r#"{OVERLAY_PREAMBLE}
$vs = [System.Windows.Forms.SystemInformation]::VirtualScreen
$form = New-Object MidoriOverlayForm
$form.FormBorderStyle = 'None'
$form.ShowInTaskbar = $false
$form.TopMost = $true
$form.Bounds = $vs
$form.BackColor = [System.Drawing.Color]::Magenta
$form.TransparencyKey = [System.Drawing.Color]::Magenta
$cx = [int]($vs.Width * [double]$env:MIDORI_OVERLAY_X / 100)
$cy = [int]($vs.Height * [double]$env:MIDORI_OVERLAY_Y / 100)
$form.Add_Paint({{
    param($sender, $e)
    try {{
        $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(245, 158, 11), 4)
        $e.Graphics.DrawEllipse($pen, $cx - 42, $cy - 42, 84, 84)
        $font = New-Object System.Drawing.Font('Segoe UI', 13, [System.Drawing.FontStyle]::Bold)
        $text = $env:MIDORI_OVERLAY_TEXT
        $size = $e.Graphics.MeasureString($text, $font)
        $lx = [Math]::Max(8, [Math]::Min($cx - $size.Width / 2, $vs.Width - $size.Width - 24))
        $ly = $cy + 54
        if ($ly + $size.Height + 16 -gt $vs.Height) {{ $ly = $cy - 54 - $size.Height - 16 }}
        $brush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(24, 18, 4))
        $e.Graphics.FillRectangle($brush, $lx - 8, $ly - 6, $size.Width + 16, $size.Height + 12)
        $textBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(251, 191, 36))
        $e.Graphics.DrawString($text, $font, $textBrush, $lx, $ly)
    }} catch {{ }}
}})
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 200
$started = Get-Date
$timer.Add_Tick({{
    if ((Test-Path $env:MIDORI_OVERLAY_STOP) -or ((Get-Date) - $started).TotalSeconds -gt [double]$env:MIDORI_OVERLAY_SECONDS) {{
        $timer.Stop(); $form.Close()
    }}
}})
$timer.Start()
[System.Windows.Forms.Application]::Run($form)
}} catch {{ }}
"#
    );
    spawn_overlay(
        &script,
        &[
            ("MIDORI_OVERLAY_TEXT", label.to_string()),
            ("MIDORI_OVERLAY_STOP", stop.to_string_lossy().to_string()),
            ("MIDORI_OVERLAY_X", format!("{:.2}", x_pct.clamp(0.0, 100.0))),
            ("MIDORI_OVERLAY_Y", format!("{:.2}", y_pct.clamp(0.0, 100.0))),
            ("MIDORI_OVERLAY_SECONDS", seconds.max(1).to_string()),
        ],
    );
}

/// Close only the annotation layer, leaving the session banner up.
pub fn clear_annotation(data_dir: &Path) {
    let _ = std::fs::write(annotate_stop_path(data_dir), "stop");
}

/// Close every overlay layer. Called on every session exit path.
pub fn clear_overlay(data_dir: &Path) {
    let _ = std::fs::write(banner_stop_path(data_dir), "stop");
    let _ = std::fs::write(annotate_stop_path(data_dir), "stop");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_parsing_and_values() {
        assert_eq!(SkydiveSpeed::parse(Some("fastest")), SkydiveSpeed::Fastest);
        assert_eq!(SkydiveSpeed::parse(Some(" Fast ")), SkydiveSpeed::Fastest);
        assert_eq!(SkydiveSpeed::parse(Some("default")), SkydiveSpeed::Default);
        assert_eq!(SkydiveSpeed::parse(Some("banana")), SkydiveSpeed::Default);
        assert_eq!(SkydiveSpeed::parse(None), SkydiveSpeed::Default);
        assert_eq!(SkydiveSpeed::Default.settle_ms(), 600);
        assert_eq!(SkydiveSpeed::Fastest.settle_ms(), 250);
        assert_eq!(SkydiveSpeed::Default.vision_max_width(), 1280);
        assert_eq!(SkydiveSpeed::Fastest.vision_max_width(), 960);
        assert_eq!(SkydiveSpeed::Fastest.as_str(), "fastest");
    }

    #[test]
    fn frame_signature_detects_change() {
        let a = vec![7u8; 100_000];
        let mut b = a.clone();
        assert_eq!(frame_signature(&a), frame_signature(&a));
        b[50_000] = 9;
        assert_ne!(frame_signature(&a), frame_signature(&b));
        assert_ne!(frame_signature(&a), frame_signature(&a[..50_000]));
    }

    #[test]
    fn sensitive_actions_classified() {
        assert!(is_sensitive_action("click", "Click Send to deliver the email", None));
        assert!(is_sensitive_action("click", "Confirm delete of the file", None));
        assert!(is_sensitive_action("key", "Press enter to submit the form", None));
        assert!(is_sensitive_action("click", "Pay now button", None));
        assert!(is_sensitive_action("type", "Type the password", None));
        assert!(!is_sensitive_action("click", "Open the settings menu", None));
        assert!(!is_sensitive_action("scroll", "Scroll down to read more", None));
        assert!(!is_sensitive_action("annotate", "This is the Send button", None));
        assert!(!is_sensitive_action("done", "Email sent", None));
    }

    #[test]
    fn control_session_steer_and_stop() {
        let control = SkydiveControl::new();
        assert!(!control.push_steer("too early"));
        assert!(control.begin("s-1"));
        assert!(!control.begin("s-2"));
        assert!(control.is_active());
        assert!(control.push_steer("  use the other tab  "));
        assert!(control.has_steer());
        assert_eq!(control.drain_steer(), vec!["use the other tab".to_string()]);
        assert!(!control.stop_requested());
        control.request_stop();
        assert!(control.stop_requested());
        control.finish("s-2");
        assert!(control.is_active());
        control.finish("s-1");
        assert!(!control.is_active());
        assert!(!control.stop_requested());
    }
}
