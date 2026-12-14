<#
.SYNOPSIS
  One-click setup for budaya-lab/Jawi-OCR-Qwen-v2 (Q4_K_M GGUF, ~4.5 GB) in local Ollama.
  Once imported as `jawi-ocr-qwen-v2`, ArkibVision auto-detects it as the Stage 6 Jawi VLM fallback
  (suggestion-only, gated by harakat stripper + Malay Morphology + DBP Lexicon).
#>
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$ModelsDir = Join-Path $Root "models"
$HfDir = Join-Path $ModelsDir "hf_jawi_ocr_qwen_v2"
$LlamaDir = Join-Path $ModelsDir "llama.cpp"
$OutFp16 = Join-Path $ModelsDir "jawi-ocr-qwen-v2-f16.gguf"
$OutQ4 = Join-Path $ModelsDir "jawi-ocr-qwen-v2-Q4_K_M.gguf"
$OutMmproj = Join-Path $ModelsDir "jawi-ocr-qwen-v2-mmproj-f16.gguf"
$Modelfile = Join-Path $ModelsDir "Modelfile.jawi-ocr-qwen-v2"

New-Item -ItemType Directory -Force -Path $ModelsDir | Out-Null

Write-Host "[1/4] Downloading budaya-lab/Jawi-OCR-Qwen-v2 from Hugging Face (~15 GB)..." -ForegroundColor Cyan
if (-not (Test-Path (Join-Path $HfDir "config.json"))) {
    python -m pip install -q huggingface_hub
    python -c "from huggingface_hub import snapshot_download; snapshot_download('budaya-lab/Jawi-OCR-Qwen-v2', local_dir=r'$HfDir')"
} else {
    Write-Host "  Already downloaded at $HfDir" -ForegroundColor Green
}

Write-Host "[2/4] Preparing llama.cpp converter..." -ForegroundColor Cyan
if (-not (Test-Path (Join-Path $LlamaDir "convert_hf_to_gguf.py"))) {
    git clone --depth 1 https://github.com/ggml-org/llama.cpp.git $LlamaDir
}
python -m pip install -q -r (Join-Path $LlamaDir "requirements\requirements-convert_hf_to_gguf.txt")

Write-Host "[3/4] Converting Hugging Face weights + vision projector (mmproj) to GGUF..." -ForegroundColor Cyan
if (-not (Test-Path $OutFp16)) {
    python (Join-Path $LlamaDir "convert_hf_to_gguf.py") $HfDir --outfile $OutFp16 --outtype f16
}
if (-not (Test-Path $OutMmproj)) {
    python (Join-Path $LlamaDir "convert_hf_to_gguf.py") $HfDir --mmproj --outfile $OutMmproj --outtype f16
}

$QuantBin = Get-Command llama-quantize -ErrorAction SilentlyContinue
if ($QuantBin) {
    Write-Host "  Quantizing to Q4_K_M (~4.5 GB) for 16 GB RAM CPU..." -ForegroundColor Cyan
    & $QuantBin.Source $OutFp16 $OutQ4 Q4_K_M
} else {
    Write-Host "  llama-quantize not on PATH; using Ollama built-in quantization (-q Q4_K_M)..." -ForegroundColor Yellow
    Copy-Item $OutFp16 $OutQ4 -Force
}

Write-Host "[4/4] Importing into Ollama as 'jawi-ocr-qwen-v2'..." -ForegroundColor Cyan
Push-Location $ModelsDir
try {
    ollama create jawi-ocr-qwen-v2 -q Q4_K_M -f $Modelfile
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "DONE! Verifying Ollama models:" -ForegroundColor Green
ollama list | Select-String "jawi-ocr-qwen-v2"
Write-Host "ArkibVision will now AUTO-DETECT 'jawi-ocr-qwen-v2' on the next Jawi OCR call (no restart needed)." -ForegroundColor Green
