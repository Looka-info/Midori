# Midori one-line installer.
#
#   irm https://raw.githubusercontent.com/Looka-info/Midori/main/install.ps1 | iex
#
# Downloads the latest GitHub release, verifies its SHA256 checksum,
# and installs to %LOCALAPPDATA%\Midori. Your existing .env and data
# folder are preserved on upgrade. No admin needed.
#
# When run as a file you can also pass switches:
#   .\install.ps1 -StartWithWindows -SkipOllama
param(
    [switch]$StartWithWindows,
    [switch]$SkipOllama,
    [string]$Repo = "Looka-info/Midori",
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Midori")
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Write-Step($msg) { Write-Host "==> $msg" -ForegroundColor Cyan }

Write-Step "Looking up the latest Midori release ($Repo)"
$headers = @{ "User-Agent" = "Midori-Installer"; "Accept" = "application/vnd.github+json" }
try {
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers $headers
} catch {
    throw "Could not reach GitHub, or no release is published yet. The first release appears after a v* tag is pushed. Until then, build from source: git clone https://github.com/$Repo then cargo run --release. ($($_.Exception.Message))"
}

$zipAsset = $release.assets | Where-Object { $_.name -like "*-windows-x64.zip" } | Select-Object -First 1
$sumsAsset = $release.assets | Where-Object { $_.name -eq "SHA256SUMS.txt" } | Select-Object -First 1
if (-not $zipAsset -or -not $sumsAsset) {
    throw "Release $($release.tag_name) has no Windows zip with SHA256SUMS.txt. Nothing was installed."
}
$expectedPrefix = "https://github.com/$Repo/releases/download/"
foreach ($asset in @($zipAsset, $sumsAsset)) {
    if (-not $asset.browser_download_url.StartsWith($expectedPrefix)) {
        throw "Refusing unexpected download URL: $($asset.browser_download_url)"
    }
}

$work = Join-Path $env:TEMP ("midori-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $work | Out-Null
try {
    $zipPath = Join-Path $work $zipAsset.name
    $sumsPath = Join-Path $work "SHA256SUMS.txt"
    Write-Step "Downloading $($zipAsset.name) ($($release.tag_name))"
    Invoke-WebRequest -Uri $zipAsset.browser_download_url -Headers $headers -OutFile $zipPath
    Invoke-WebRequest -Uri $sumsAsset.browser_download_url -Headers $headers -OutFile $sumsPath

    Write-Step "Verifying SHA256 checksum"
    $expected = $null
    foreach ($line in Get-Content -LiteralPath $sumsPath) {
        $fields = $line -split "\s+"
        if ($fields.Count -ge 2 -and $fields[1].TrimStart("*") -eq $zipAsset.name) {
            $expected = $fields[0].ToLower()
        }
    }
    if (-not $expected) { throw "SHA256SUMS.txt has no entry for $($zipAsset.name). Aborting." }
    $actual = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLower()
    if ($actual -ne $expected) {
        throw "Checksum mismatch. Expected $expected, got $actual. Aborting, nothing was installed."
    }
    Write-Host "    Checksum OK" -ForegroundColor Green

    $staging = Join-Path $work "staging"
    Expand-Archive -LiteralPath $zipPath -DestinationPath $staging -Force
    $stagedRoot = $staging
    if (-not (Test-Path -LiteralPath (Join-Path $stagedRoot "midori.exe"))) {
        $inner = Get-ChildItem -LiteralPath $staging -Directory |
            Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName "midori.exe") } |
            Select-Object -First 1
        if ($inner) { $stagedRoot = $inner.FullName }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $stagedRoot "midori.exe"))) {
        throw "The release zip did not contain midori.exe. Nothing was installed."
    }

    $running = Get-Process -Name "midori" -ErrorAction SilentlyContinue
    if ($running) {
        Write-Step "Stopping the running Midori so her files can be replaced"
        $running | Stop-Process -Force
        Start-Sleep -Seconds 1
    }

    Write-Step "Installing to $InstallDir (your .env and data are preserved)"
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Get-ChildItem -LiteralPath $stagedRoot |
        Where-Object { $_.Name -notin @(".env", "data") } |
        ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $InstallDir -Recurse -Force }
    New-Item -ItemType Directory -Force -Path (Join-Path $InstallDir "data") | Out-Null
    $envPath = Join-Path $InstallDir ".env"
    if (-not (Test-Path -LiteralPath $envPath)) {
        Copy-Item -LiteralPath (Join-Path $InstallDir ".env.example") -Destination $envPath
        Write-Host "    Created .env from the example. Change MIDORI_PIN in $envPath before exposing her beyond your Wi-Fi." -ForegroundColor Yellow
    }

    Write-Step "Creating the Start Menu shortcut"
    $programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path $programs "Midori.lnk"))
    $shortcut.TargetPath = Join-Path $InstallDir "midori.exe"
    $shortcut.WorkingDirectory = $InstallDir
    $shortcut.Description = "Midori, your local AI assistant"
    $shortcut.Save()

    if ($StartWithWindows) {
        $runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
        Set-ItemProperty -Path $runKey -Name "Midori" -Value ('"' + (Join-Path $InstallDir "midori.exe") + '"')
        Write-Host "    Midori will start with Windows." -ForegroundColor Green
    }

    if (-not $SkipOllama) {
        Write-Step "Setting up Ollama and her models (skip next time with -SkipOllama)"
        & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $InstallDir "setup_ollama.ps1")
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "Ollama setup did not finish. Midori is installed; run setup_ollama.ps1 from $InstallDir when ready."
        }
    }

    Write-Step "Launching Midori $($release.tag_name)"
    Start-Process -FilePath (Join-Path $InstallDir "midori.exe") -WorkingDirectory $InstallDir
    $lan = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
        Where-Object { $_.IPAddress -notlike "169.254.*" -and $_.IPAddress -ne "127.0.0.1" } |
        Select-Object -First 1 -ExpandProperty IPAddress
    Write-Host ""
    Write-Host "Midori is installed and running." -ForegroundColor Green
    Write-Host "  On this PC:  http://localhost:8420"
    if ($lan) { Write-Host "  On your phone (same Wi-Fi or Tailscale):  http://${lan}:8420" }
    Write-Host "  Unlock with the PIN in $envPath"
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
