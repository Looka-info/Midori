//! In-app auto-update from GitHub Releases.
//!
//! Midori checks the latest release of her own repo, and when the owner
//! taps UPDATE she downloads the Windows zip, verifies its SHA256
//! against the release SHA256SUMS.txt, stages it, and hands off to a
//! small PowerShell updater that swaps the files after this process
//! exits and relaunches her. The owner's .env and data folder are
//! never touched. No new crates: reqwest, sha2 and hex were already
//! dependencies.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_UPDATE_REPO: &str = "Looka-info/Midori";

#[derive(Clone, Debug, Serialize)]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub update_available: bool,
    pub release_url: String,
    pub notes: String,
    pub zip_name: String,
    #[serde(skip_serializing)]
    pub zip_url: String,
    #[serde(skip_serializing)]
    pub sums_url: String,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Parse "v0.2.0", "0.2.0" or "0.2.0-beta.1" into (major, minor, patch).
pub fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let trimmed = value.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next().unwrap_or("0").parse().ok()?;
    let patch: u64 = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Find the expected hash for one file inside a SHA256SUMS.txt body.
/// Lines look like "<64 hex>  <filename>" (the "*" binary marker that
/// some tools add before the filename is tolerated).
pub fn parse_checksums(text: &str, file_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let hash = fields.next()?;
        let name = fields.next()?.trim_start_matches('*');
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if base == file_name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok_part = |p: Option<&str>| {
        p.map(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .unwrap_or(false)
    };
    ok_part(parts.next()) && ok_part(parts.next()) && parts.next().is_none()
}

/// Pick the Windows zip and checksum file out of a release. Download
/// URLs must point at this repo's own release downloads, so a tampered
/// or unexpected payload can never send Midori somewhere else.
fn select_assets(release: &Release, repo: &str) -> Result<(Asset, Asset), String> {
    let prefix = format!("https://github.com/{repo}/releases/download/");
    let mut zip: Option<&Asset> = None;
    let mut sums: Option<&Asset> = None;
    for asset in &release.assets {
        if !asset.browser_download_url.starts_with(&prefix) {
            continue;
        }
        if asset.name.ends_with("-windows-x64.zip") {
            zip = Some(asset);
        } else if asset.name == "SHA256SUMS.txt" {
            sums = Some(asset);
        }
    }
    match (zip, sums) {
        (Some(z), Some(s)) => Ok((
            Asset {
                name: z.name.clone(),
                browser_download_url: z.browser_download_url.clone(),
            },
            Asset {
                name: s.name.clone(),
                browser_download_url: s.browser_download_url.clone(),
            },
        )),
        _ => Err(
            "The latest release has no Windows zip with SHA256SUMS.txt yet.".to_string(),
        ),
    }
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("Midori/{CURRENT_VERSION}"))
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| format!("Could not build HTTP client: {e}"))
}

pub async fn check_latest(repo: &str) -> Result<UpdateInfo, String> {
    if !valid_repo(repo) {
        return Err(format!("Invalid update repo '{repo}'. Expected owner/repo."));
    }
    let client = http_client()?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Update check failed: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(
            "No published release yet. The first release appears after a v* tag is pushed."
                .to_string(),
        );
    }
    let release: Release = resp
        .error_for_status()
        .map_err(|e| format!("Update check failed: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Could not read the release info: {e}"))?;
    let (zip, sums) = select_assets(&release, repo)?;
    let latest = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    Ok(UpdateInfo {
        current: CURRENT_VERSION.to_string(),
        update_available: is_newer(&latest, CURRENT_VERSION),
        latest,
        release_url: release.html_url.clone(),
        notes: release.body.clone().unwrap_or_default(),
        zip_name: zip.name,
        zip_url: zip.browser_download_url,
        sums_url: sums.browser_download_url,
    })
}

async fn download(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    let bytes = resp
        .error_for_status()
        .map_err(|e| format!("Download failed: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    Ok(bytes.to_vec())
}

fn ps_single_quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// True when running from a cargo build folder, where swapping files
/// would fight the developer workflow instead of updating an install.
fn is_dev_build(exe: &Path) -> bool {
    let parts: Vec<String> = exe
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    parts
        .windows(2)
        .any(|w| w[0] == "target" && w[1] == "debug")
}

/// Download, verify and stage the update, then spawn the detached
/// updater script. The caller responds to the owner and exits the
/// process; the script waits for that exit, swaps files, relaunches.
pub async fn apply_update(repo: &str, data_dir: &Path) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot find own exe: {e}"))?;
    if is_dev_build(&exe)
        && std::env::var("MIDORI_ALLOW_DEV_UPDATE").ok().as_deref() != Some("1")
    {
        return Err(
            "This is a dev build running from target/debug, so auto-update is off. \
             Install a release build, or set MIDORI_ALLOW_DEV_UPDATE=1 to force it."
                .to_string(),
        );
    }
    let install_dir = exe
        .parent()
        .ok_or_else(|| "Cannot find the install folder.".to_string())?
        .to_path_buf();

    let info = check_latest(repo).await?;
    if !info.update_available {
        return Err(format!(
            "Midori {} is already the latest release.",
            info.current
        ));
    }

    let updates_dir = data_dir.join("updates");
    std::fs::create_dir_all(&updates_dir)
        .map_err(|e| format!("Cannot create {}: {e}", updates_dir.display()))?;
    let updates_dir = std::fs::canonicalize(&updates_dir).unwrap_or(updates_dir);

    let client = http_client()?;
    let zip_bytes = download(&client, &info.zip_url).await?;
    let sums_bytes = download(&client, &info.sums_url).await?;
    let sums_text = String::from_utf8_lossy(&sums_bytes);
    let expected = parse_checksums(&sums_text, &info.zip_name).ok_or_else(|| {
        format!("SHA256SUMS.txt has no entry for {}.", info.zip_name)
    })?;
    let actual = sha256_hex(&zip_bytes);
    if actual != expected {
        return Err(format!(
            "Checksum mismatch for {}. Expected {expected}, got {actual}. Update aborted, nothing was changed.",
            info.zip_name
        ));
    }

    let zip_path = updates_dir.join(&info.zip_name);
    std::fs::write(&zip_path, &zip_bytes)
        .map_err(|e| format!("Cannot save the update zip: {e}"))?;

    let staging = updates_dir.join(format!("staging-{}", info.latest));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)
        .map_err(|e| format!("Cannot create staging folder: {e}"))?;
    let expand = format!(
        "Expand-Archive -LiteralPath {} -DestinationPath {} -Force",
        ps_single_quoted(&zip_path),
        ps_single_quoted(&staging)
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &expand])
        .status()
        .map_err(|e| format!("Could not run PowerShell to extract the update: {e}"))?;
    if !status.success() {
        return Err("Extracting the update zip failed. Nothing was changed.".to_string());
    }

    // The release zip holds files at its root; tolerate one wrapper
    // folder too, so packaging changes never break the updater.
    let staged_root = find_staged_root(&staging).ok_or_else(|| {
        "The update zip did not contain midori.exe. Nothing was changed.".to_string()
    })?;

    let script_path = updates_dir.join("updater.ps1");
    std::fs::write(&script_path, UPDATER_SCRIPT)
        .map_err(|e| format!("Cannot write the updater script: {e}"))?;
    let log_path = updates_dir.join("update.log");

    spawn_updater(&script_path, &staged_root, &install_dir, &log_path)?;

    Ok(format!(
        "Updating to Midori {}. She will restart in a few seconds. Your .env and data stay untouched.",
        info.latest
    ))
}

fn find_staged_root(staging: &Path) -> Option<PathBuf> {
    if staging.join("midori.exe").is_file() {
        return Some(staging.to_path_buf());
    }
    let entries = std::fs::read_dir(staging).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join("midori.exe").is_file() {
            return Some(path);
        }
    }
    None
}

fn spawn_updater(
    script: &Path,
    staging: &Path,
    install_dir: &Path,
    log: &Path,
) -> Result<(), String> {
    let pid = std::process::id().to_string();
    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ])
    .arg(script)
    .args(["-PidToWait", &pid, "-StagingDir"])
    .arg(staging)
    .arg("-InstallDir")
    .arg(install_dir)
    .arg("-LogPath")
    .arg(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | DETACHED_PROCESS: survives this process exiting.
        cmd.creation_flags(0x0800_0000 | 0x0000_0008);
    }
    cmd.spawn()
        .map_err(|e| format!("Could not start the updater: {e}"))?;
    Ok(())
}

const UPDATER_SCRIPT: &str = r#"param(
    [Parameter(Mandatory = $true)][int]$PidToWait,
    [Parameter(Mandatory = $true)][string]$StagingDir,
    [Parameter(Mandatory = $true)][string]$InstallDir,
    [Parameter(Mandatory = $true)][string]$LogPath
)
$ErrorActionPreference = "Continue"
function Log($msg) {
    $line = "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') $msg"
    Add-Content -LiteralPath $LogPath -Value $line
}
Log "Updater started. Waiting for Midori (PID $PidToWait) to exit."
$deadline = (Get-Date).AddSeconds(60)
while ((Get-Date) -lt $deadline) {
    if (-not (Get-Process -Id $PidToWait -ErrorAction SilentlyContinue)) { break }
    Start-Sleep -Milliseconds 400
}
if (Get-Process -Id $PidToWait -ErrorAction SilentlyContinue) {
    Log "Midori did not exit in time. Update aborted, nothing changed."
    exit 1
}
$exe = Join-Path $InstallDir "midori.exe"
if (Test-Path -LiteralPath $exe) {
    Copy-Item -LiteralPath $exe -Destination "$exe.bak" -Force
    Log "Backed up current exe to midori.exe.bak"
}
# Copy the staged release over the install folder. The owner's .env
# and data folder are never overwritten.
Get-ChildItem -LiteralPath $StagingDir | Where-Object { $_.Name -notin @(".env", "data") } | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination $InstallDir -Recurse -Force
    Log "Installed $($_.Name)"
}
if (-not (Test-Path -LiteralPath (Join-Path $InstallDir ".env"))) {
    $example = Join-Path $InstallDir ".env.example"
    if (Test-Path -LiteralPath $example) {
        Copy-Item -LiteralPath $example -Destination (Join-Path $InstallDir ".env")
        Log "Created .env from .env.example (first install)"
    }
}
Log "Relaunching Midori from $InstallDir"
Start-Process -FilePath $exe -WorkingDirectory $InstallDir
Log "Update finished."
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing_and_compare() {
        assert_eq!(parse_version("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_version("1.10.3"), Some((1, 10, 3)));
        assert_eq!(parse_version("v1.2.0-beta.1"), Some((1, 2, 0)));
        assert_eq!(parse_version("banana"), None);
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("banana", "0.2.0"));
    }

    #[test]
    fn checksum_file_parsing() {
        let text = "abc123  other.zip\n\
                    E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855  Midori-0.2.0-windows-x64.zip\n\
                    ffff *SHA256SUMS.txt\n";
        assert_eq!(
            parse_checksums(text, "Midori-0.2.0-windows-x64.zip").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(parse_checksums(text, "missing.zip"), None);
        assert_eq!(parse_checksums(text, "other.zip"), None);
    }

    #[test]
    fn sha256_known_value() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn asset_selection_and_url_guard() {
        let release: Release = serde_json::from_str(
            r#"{
              "tag_name": "v0.3.0",
              "html_url": "https://github.com/Looka-info/Midori/releases/tag/v0.3.0",
              "body": "notes",
              "assets": [
                {"name": "Midori-Setup-0.3.0.exe",
                 "browser_download_url": "https://github.com/Looka-info/Midori/releases/download/v0.3.0/Midori-Setup-0.3.0.exe"},
                {"name": "Midori-0.3.0-windows-x64.zip",
                 "browser_download_url": "https://github.com/Looka-info/Midori/releases/download/v0.3.0/Midori-0.3.0-windows-x64.zip"},
                {"name": "SHA256SUMS.txt",
                 "browser_download_url": "https://github.com/Looka-info/Midori/releases/download/v0.3.0/SHA256SUMS.txt"}
              ]
            }"#,
        )
        .unwrap();
        let (zip, sums) = select_assets(&release, DEFAULT_UPDATE_REPO).unwrap();
        assert_eq!(zip.name, "Midori-0.3.0-windows-x64.zip");
        assert_eq!(sums.name, "SHA256SUMS.txt");

        // A zip hosted anywhere else must be rejected.
        let evil: Release = serde_json::from_str(
            r#"{
              "tag_name": "v9.9.9",
              "assets": [
                {"name": "Midori-9.9.9-windows-x64.zip",
                 "browser_download_url": "https://evil.example.com/Midori-9.9.9-windows-x64.zip"},
                {"name": "SHA256SUMS.txt",
                 "browser_download_url": "https://github.com/Looka-info/Midori/releases/download/v9.9.9/SHA256SUMS.txt"}
              ]
            }"#,
        )
        .unwrap();
        assert!(select_assets(&evil, DEFAULT_UPDATE_REPO).is_err());
    }

    #[test]
    fn repo_validation_and_dev_build() {
        assert!(valid_repo("Looka-info/Midori"));
        assert!(!valid_repo("Looka-info"));
        assert!(!valid_repo("a/b/c"));
        assert!(!valid_repo("a b/c"));
        assert!(is_dev_build(Path::new(
            r"C:\dev\Midori\target\debug\midori.exe"
        )));
        assert!(!is_dev_build(Path::new(
            r"C:\Users\Umer\AppData\Local\Midori\midori.exe"
        )));
    }
}
