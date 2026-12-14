<#
.SYNOPSIS
  One-click setup for budaya-lab/Jawi-OCR-Qwen-v2 (Q4_K_M, ~4.5 GB) in local Ollama.
  Uses an isolated Python 3.11 venv (no global pip installs).
  Once imported as `jawi-ocr-qwen-v2`, ArkibVision auto-detects it as the Stage 6 Jawi VLM fallback.
#>
$ErrorActionPreference = "Stop"

if (Test-Path "C:\Program Files\Git\cmd") {
    $env:PATH = "C:\Program Files\Git\cmd;$env:PATH"
}

$Root = Split-Path -Parent $PSScriptRoot
$ModelsDir = Join-Path $Root "models"
$VenvDir = Join-Path $ModelsDir ".venv_jawi_gguf"
$HfDir = Join-Path $ModelsDir "hf_jawi_ocr_qwen_v2"
$LlamaDir = Join-Path $ModelsDir "llama.cpp"
$OutFp16 = Join-Path $ModelsDir "jawi-ocr-qwen-v2-f16.gguf"
$OutMmproj = Join-Path $ModelsDir "jawi-ocr-qwen-v2-mmproj-f16.gguf"
$ModelfileDirect = Join-Path $ModelsDir "Modelfile.jawi-ocr-qwen-v2-direct"
$ModelfileGguf = Join-Path $ModelsDir "Modelfile.jawi-ocr-qwen-v2"

New-Item -ItemType Directory -Force -Path $ModelsDir | Out-Null

# Pick native Windows Python (avoid MSYS2 python)
$BasePy = @(
    "$env:LOCALAPPDATA\Programs\Python\Python311\python.exe",
    "$env:LOCALAPPDATA\Programs\Python\Python310\python.exe",
    "$env:LOCALAPPDATA\Programs\Python\Python313\python.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $BasePy) { throw "Native Windows Python 3.10+ not found." }

$VenvPy = Join-Path $VenvDir "Scripts\python.exe"
if (-not (Test-Path $VenvPy)) {
    Write-Host "[0/4] Creating isolated Python venv at $VenvDir..." -ForegroundColor Cyan
    & $BasePy -m venv $VenvDir
}

Write-Host "[1/4] Downloading budaya-lab/Jawi-OCR-Qwen-v2 from Hugging Face (~15 GB)..." -ForegroundColor Cyan
& $VenvPy -m pip install -q --upgrade huggingface_hub hf_transfer
$env:HF_HUB_ENABLE_HF_TRANSFER = "1"
& $VenvPy -c "from huggingface_hub import snapshot_download; snapshot_download('budaya-lab/Jawi-OCR-Qwen-v2', local_dir=r'$HfDir', ignore_patterns=['model.safetensors'])"

# Ensure Ollama daemon is running
$ollamaUp = $false
try {
    $r = Invoke-WebRequest -UseBasicParsing -Uri "http://127.0.0.1:11434/api/tags" -TimeoutSec 2
    if ($r.StatusCode -eq 200) { $ollamaUp = $true }
} catch {}
if (-not $ollamaUp) {
    Write-Host "  Starting Ollama daemon..." -ForegroundColor Yellow
    Start-Process -FilePath "ollama" -ArgumentList "serve" -WindowStyle Hidden
    Start-Sleep -Seconds 3
}

Write-Host "[2/4] Trying direct Ollama safetensors import + Q4_K_M quantization..." -ForegroundColor Cyan
@"
FROM ./hf_jawi_ocr_qwen_v2
PARAMETER temperature 0
PARAMETER num_ctx 4096
SYSTEM """You are a specialized Jawi manuscript OCR model for Arkib Negara Malaysia. Transcribe every line of visible Jawi text verbatim in pure unvocalized Jawi letters ONLY (never add Arabic harakat/baris vowel marks). Preserve the 6 unique Jawi letters (چ ڠ ڤ ݢ ۏ ڽ) accurately. Do not translate, summarize, or guess missing words."""
"@ | Set-Content -Encoding UTF8 $ModelfileDirect

$DirectOk = $false
Push-Location $ModelsDir
try {
    & ollama create jawi-ocr-qwen-v2 -q Q4_K_M -f $ModelfileDirect
    if ($LASTEXITCODE -eq 0) { $DirectOk = $true }
} catch {
    $DirectOk = $false
} finally {
    Pop-Location
}

if (-not $DirectOk) {
    Write-Host "[3/4] Direct import unsupported; converting via llama.cpp GGUF..." -ForegroundColor Yellow
    if (-not (Test-Path (Join-Path $LlamaDir "convert_hf_to_gguf.py"))) {
        & git clone --depth 1 https://github.com/ggml-org/llama.cpp.git $LlamaDir
    }
    & $VenvPy -m pip install -q -r (Join-Path $LlamaDir "requirements\requirements-convert_hf_to_gguf.txt")
    if (-not (Test-Path $OutFp16)) {
        & $VenvPy (Join-Path $LlamaDir "convert_hf_to_gguf.py") $HfDir --outfile $OutFp16 --outtype f16
    }
    if (-not (Test-Path $OutMmproj)) {
        & $VenvPy (Join-Path $LlamaDir "convert_hf_to_gguf.py") $HfDir --mmproj --outfile $OutMmproj --outtype f16
    }
    Write-Host "[4/4] Importing GGUF into Ollama as 'jawi-ocr-qwen-v2' (Q4_K_M)..." -ForegroundColor Cyan
    Push-Location $ModelsDir
    try {
        & ollama create jawi-ocr-qwen-v2 -q Q4_K_M -f $ModelfileGguf
        if ($LASTEXITCODE -ne 0) { throw "ollama create failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

Write-Host ""
Write-Host "DONE! Verifying Ollama models:" -ForegroundColor Green
& ollama list | Select-String "jawi-ocr-qwen-v2"
Write-Host "ArkibVision will now AUTO-DETECT 'jawi-ocr-qwen-v2' on the next Jawi OCR call (no restart needed)." -ForegroundColor Green
