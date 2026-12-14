<#
.SYNOPSIS
  One-click setup for budaya-lab/Jawi-OCR-Qwen-v2 (Qwen2.5-VL-3B fine-tuned for Jawi) in local Ollama.
  Uses an isolated Python 3.11 venv (no global pip installs).
  Once imported as `jawi-ocr-qwen-v2:latest`, ArkibVision auto-detects it as the Stage 6 Jawi VLM fallback.
#>
$ErrorActionPreference = "Stop"

if (Test-Path "C:\Program Files\Git\cmd") {
    $env:PATH = "C:\Program Files\Git\cmd;$env:PATH"
}
$env:OLLAMA_HOST = "http://127.0.0.1:11434"

$Root = Split-Path -Parent $PSScriptRoot
$ModelsDir = Join-Path $Root "models"
$VenvDir = Join-Path $ModelsDir ".venv_jawi_gguf"
$HfDir = Join-Path $ModelsDir "hf_jawi_ocr_qwen_v2"
$LlamaDir = Join-Path $ModelsDir "llama.cpp"
$OutQ8 = Join-Path $ModelsDir "jawi-ocr-qwen-v2-q8_0.gguf"
$OutMmproj = Join-Path $ModelsDir "jawi-ocr-qwen-v2-mmproj-f16.gguf"
$Modelfile = Join-Path $ModelsDir "Modelfile.jawi-ocr-qwen-v2"

New-Item -ItemType Directory -Force -Path $ModelsDir | Out-Null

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

Write-Host "[1/4] Downloading budaya-lab/Jawi-OCR-Qwen-v2 + clean Qwen2.5-VL tokenizer..." -ForegroundColor Cyan
& $VenvPy -m pip install -q --upgrade huggingface_hub
$env:HF_HUB_DISABLE_XET = "1"
$dlOk = $false
for ($try = 1; $try -le 4; $try++) {
    & $VenvPy -c "from huggingface_hub import snapshot_download; snapshot_download('budaya-lab/Jawi-OCR-Qwen-v2', local_dir=r'$HfDir', ignore_patterns=['model.safetensors'], max_workers=2)"
    if ($LASTEXITCODE -eq 0 -and (Test-Path (Join-Path $HfDir "model-00001-of-00004.safetensors")) -and (Test-Path (Join-Path $HfDir "model-00004-of-00004.safetensors"))) {
        $dlOk = $true
        break
    }
    Start-Sleep -Seconds 5
}
if (-not $dlOk) { throw "Failed to download all 4 safetensors shards from Hugging Face." }

foreach ($tf in @("vocab.json", "merges.txt", "tokenizer.json", "tokenizer_config.json")) {
    Invoke-WebRequest -UseBasicParsing "https://huggingface.co/Qwen/Qwen2.5-VL-3B-Instruct/resolve/main/$tf" -OutFile (Join-Path $HfDir $tf)
}

Write-Host "[2/4] Preparing llama.cpp converter..." -ForegroundColor Cyan
if (-not (Test-Path (Join-Path $LlamaDir "convert_hf_to_gguf.py"))) {
    & git clone --depth 1 https://github.com/ggml-org/llama.cpp.git $LlamaDir
}
& $VenvPy -m pip install -q -r (Join-Path $LlamaDir "requirements\requirements-convert_hf_to_gguf.txt")

Write-Host "[3/4] Exporting Q8_0 GGUF (3.3 GB) + Vision Projector mmproj (1.25 GB)..." -ForegroundColor Cyan
if (-not (Test-Path $OutQ8)) {
    & $VenvPy (Join-Path $LlamaDir "convert_hf_to_gguf.py") $HfDir --outfile $OutQ8 --outtype q8_0
}
if (-not (Test-Path $OutMmproj)) {
    & $VenvPy (Join-Path $LlamaDir "convert_hf_to_gguf.py") $HfDir --mmproj --outfile $OutMmproj --outtype f16
}

Write-Host "[4/4] Importing into Ollama as 'jawi-ocr-qwen-v2:latest'..." -ForegroundColor Cyan
Push-Location $ModelsDir
try {
    & ollama create jawi-ocr-qwen-v2 -f $Modelfile
    if ($LASTEXITCODE -ne 0) { throw "ollama create failed with exit code $LASTEXITCODE" }
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "DONE! Verifying Ollama models:" -ForegroundColor Green
& ollama list | Select-String "jawi-ocr-qwen-v2"
Write-Host "ArkibVision will now AUTO-DETECT 'jawi-ocr-qwen-v2:latest' on the next Jawi OCR call." -ForegroundColor Green
