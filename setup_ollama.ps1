# Midori — Ollama & Local GPU Model Setup
# Stores models on G:\OllamaModels (48+ GB free) instead of C:\

$ErrorActionPreference = "Stop"

[Environment]::SetEnvironmentVariable("OLLAMA_MODELS", "G:\OllamaModels", "User")
[Environment]::SetEnvironmentVariable("OLLAMA_MAX_LOADED_MODELS", "1", "User")
$env:OLLAMA_MODELS = "G:\OllamaModels"
$env:OLLAMA_MAX_LOADED_MODELS = "1"
New-Item -ItemType Directory -Force -Path "G:\OllamaModels" | Out-Null

$ollamaExe = "$env:LOCALAPPDATA\Programs\Ollama\ollama.exe"
if (-not (Test-Path $ollamaExe)) {
    Write-Host "Downloading OllamaSetup.exe..." -ForegroundColor Cyan
    $installer = "$env:TEMP\OllamaSetup.exe"
    curl.exe -4 -L --progress-bar -o $installer "https://ollama.com/download/OllamaSetup.exe"
    Write-Host "Installing Ollama..." -ForegroundColor Cyan
    Start-Process $installer -ArgumentList "/VERYSILENT", "/NORESTART" -Wait
}

if (-not (Test-Path $ollamaExe)) {
    throw "Ollama installation did not complete. Please install from https://ollama.com/download"
}

Write-Host "Pulling uncensored chat/tool model (huihui_ai/qwen3-abliterated:4b)..." -ForegroundColor Green
& $ollamaExe pull huihui_ai/qwen3-abliterated:4b

Write-Host "Pulling coding specialist model (qwen2.5-coder:3b)..." -ForegroundColor Green
& $ollamaExe pull qwen2.5-coder:3b

Write-Host "Pulling vision model, her eyes (qwen2.5vl:3b)..." -ForegroundColor Green
& $ollamaExe pull qwen2.5vl:3b

Write-Host "Done! Installed models:" -ForegroundColor Cyan
& $ollamaExe list
