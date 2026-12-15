# Package a Midori release: zip + SHA256SUMS.txt + Inno Setup installer.
# Run after: cargo build --release
# Usage: .\scripts\package.ps1 -Version 0.2.0
param(
    [Parameter(Mandatory = $true)][string]$Version
)

$ErrorActionPreference = "Stop"
$Version = $Version.TrimStart("v", "V")
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root "dist"
$stageName = "Midori-$Version-windows-x64"
$stage = Join-Path $dist $stageName
$zipPath = Join-Path $dist "$stageName.zip"
$exe = Join-Path $root "target\release\midori.exe"

if (-not (Test-Path -LiteralPath $exe)) {
    throw "target\release\midori.exe not found. Run 'cargo build --release' first."
}

Write-Host "Packaging Midori $Version" -ForegroundColor Cyan
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

# Files that ship in the zip. The installer and the in-app updater
# create .env from .env.example only when it is missing, so a real
# .env and the data folder are never part of a release.
$ship = @(".env.example", "setup_ollama.ps1", "install.ps1", "README.md")
Copy-Item -LiteralPath $exe -Destination (Join-Path $stage "midori.exe")
foreach ($file in $ship) {
    $src = Join-Path $root $file
    if (-not (Test-Path -LiteralPath $src)) { throw "Missing release file: $file" }
    Copy-Item -LiteralPath $src -Destination (Join-Path $stage $file)
}

if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
# Zip the contents at the archive root: the updater and install.ps1
# both expect midori.exe at the top level after extraction.
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zipPath
Write-Host "Created $zipPath" -ForegroundColor Green

# Inno Setup installer, when available. CI installs it with choco;
# locally it is optional and the zip still ships without it.
$installerPath = Join-Path $dist "Midori-Setup-$Version.exe"
$isccCandidates = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
)
$iscc = $isccCandidates | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
if (-not $iscc) {
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { $iscc = $cmd.Source }
}
if ($iscc) {
    $iss = Join-Path $root "installer\midori.iss"
    Write-Host "Building installer with $iscc" -ForegroundColor Cyan
    & $iscc "/DMyAppVersion=$Version" "/DStageDir=$stage" "/O$dist" $iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with exit code $LASTEXITCODE" }
    if (-not (Test-Path -LiteralPath $installerPath)) {
        throw "Inno Setup finished but $installerPath was not created."
    }
    Write-Host "Created $installerPath" -ForegroundColor Green
} else {
    Write-Warning "Inno Setup (ISCC.exe) not found. Skipping the installer, zip only. Install it with: choco install innosetup"
}

# Checksums last, covering every asset that will be uploaded.
$sumsPath = Join-Path $dist "SHA256SUMS.txt"
$lines = @()
foreach ($asset in @($zipPath, $installerPath)) {
    if (Test-Path -LiteralPath $asset) {
        $hash = (Get-FileHash -LiteralPath $asset -Algorithm SHA256).Hash.ToLower()
        $lines += "$hash  $(Split-Path -Leaf $asset)"
    }
}
Set-Content -LiteralPath $sumsPath -Value $lines -Encoding ascii
Write-Host "Created $sumsPath" -ForegroundColor Green
$lines | ForEach-Object { Write-Host "  $_" }
