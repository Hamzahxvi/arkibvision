# ArkibVision

**Air-gapped, on-premise archival AI platform** built in **Native Rust (`#![forbid(unsafe_code)]`)** with a **LibreChat** web interface.  
`0 compiler warnings` · `104/104 passing unit tests` · `93.84% Kraken 7.3 Jawi HTR` · `45,212-entry Rust FST DBP Lexicon`

![ArkibVision Architecture Pipeline](reports/pipeline_diagram.svg)

---

## Quick Start (3 Steps)

### Prerequisites
- **Rust 1.97+** (`cargo`, `rustc`)
- **Ollama** running locally (`http://127.0.0.1:11434`) with `qwen3-vl:4b-instruct-16k`
- **Docker Desktop** (for LibreChat UI on `http://localhost:3080`)
- **ONNX models** in `models/` (`yunet_face_detector.onnx`, `patch32_v1.onnx`, optional `w600k_mbf.onnx`, and `models/runtime/onnxruntime.dll`)

### 1. Build & Run the Rust Server
```powershell
git clone https://github.com/Hamzahxvi/arkibvision.git
cd arkibvision
cargo build --release --bin arkib-server
.\target\release\arkib-server.exe
```
Verify it is up:
```powershell
curl http://127.0.0.1:8005/health
```

### 2. Connect LibreChat (or One-Click Launch)
- **One-click launch** (Ollama + `arkib-server.exe` + LibreChat):
  ```powershell
  cmd /c start.bat
  ```
- **Or connect manually in LibreChat** (`MCP Servers` → `+ Add MCP`, Transport: `SSE`, Auth: `None`):
  - **All-in-One MCP:** `http://host.docker.internal:8005/sse` *(use `127.0.0.1` if non-Docker)*
  - **Live MCP tool directory:** `http://127.0.0.1:8005/mcp`
  - For standalone MCP endpoints and `librechat.yaml` setup, see [`PLUGIN_INSTALL.md`](PLUGIN_INSTALL.md).

### 3. Open the UI
- **Chat & Arkib Canvas:** `http://localhost:3080`
- **Admin Portal:** `http://localhost:3080/#arkib-admin`

---

## Core Capabilities

| Area | What It Does |
| :--- | :--- |
| **10-Pillar Document IDP** | PaddleOCR, DocLayout-YOLO/YOLOv8n layout detection, fine-tuned multi-font **Kraken 7.3 Jawi HTR (93.84% accuracy)**, **45,212-entry zero-copy Rust FST DBP Jawi–Rumi lexicon**, W3C hOCR 1.2, Archival NER + Hijri→Masihi conversion, and OMR. |
| **Triage & PDF QA** | Dual-Track parallel scene/text triage for uploaded images, plus grounded multi-page PDF question answering. |
| **DBP Malay Translation** | Standard Bahasa Melayu Malaysia (`ms-MY`, DBP lexicon) with glossary lock and an Anti-Indonesian leakage gate. |
| **Restoration & Compare** | 3-stage photo restoration (`Restormer → Real-ESRGAN → Archival Contrast`), 5-step Jawi cleaning, damage assessment, and interactive Before/After split-slider & LCS diff. |
| **Biometrics & Forensics** | YuNet 5-point face detection + MobileFaceNet/CLIP ONNX matching, plus 4-layer media forensics (duplicate `aHash`, C2PA/IPTC/JPEG metadata, ELA/noise/LSB, Vision-AI audit). |
| **LibreChat UI & Governance** | Live execution traces, **37-letter Jawi virtual keyboard**, **SQLite WAL staged/verified HITL feedback**, **SHA-256 chain-of-custody audit log**, RTL DOCX/PDF export, and Guest vs. Admin role isolation. |

---

## Interface & Demo

> Replace these placeholders with live captures from `http://localhost:3080`.

![ArkibVision LibreChat UI Overview](docs/assets/ui-overview.png)
*LibreChat UI with royal archival theme, live execution traces, and Split-Screen Arkib Canvas.*

![ArkibVision Jawi HITL Demo](docs/assets/jawi-hitl-demo.gif)
*Kraken 7.3 Jawi HTR transcription, 37-letter Jawi virtual keyboard correction, and SQLite WAL HITL feedback.*

---

## Developer Reference

### Key HTTP Endpoints (`http://localhost:8005`)
Import [`docs/ArkibVision.postman_collection.json`](docs/ArkibVision.postman_collection.json) into Postman for ready-to-run requests.

| Method | Endpoint | Purpose |
| :--- | :--- | :--- |
| `GET` | `/health` | Server health, identity & vector counts |
| `GET` | `/mcp` | Live directory of all MCP SSE endpoints & tools |
| `GET` | `/v1/live-trace` | Real-time preprocess / model / post-process trace |
| `POST` | `/v1/chat/completions` | OpenAI-compatible pipeline endpoint (`arkib-jawi-htr`, `arkib-document-ocr`, `arkib-dbp-translator`, `arkib-image-restoration`, `arkib-face-biometrics`, `arkib-media-forensics`, `arkib-orchestrator`) |
| `POST` | `/v1/idp/analyze` | Archival NER, W3C hOCR 1.2, and OMR bundle |
| `POST` | `/v1/jawi-feedback` | Save human-confirmed Jawi/Rumi correction to SQLite WAL HITL memory |

### Common Environment Variables

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `ARKIB_PORT` | `8005` | Backend HTTP/MCP server port |
| `ARKIB_OLLAMA_URL` | `http://127.0.0.1:11434/api/chat` | Local Ollama endpoint |
| `ARKIB_VISION_MODEL` | `qwen3-vl:4b-instruct-16k` | Local multimodal model |
| `ARKIB_ADMIN_USER` / `ARKIB_ADMIN_PASS` | `admin` / `admin123` | Admin Portal credentials (override in production) |
| `LIBRECHAT_URL` | `http://localhost:3080` | Base URL for galleries & Admin Portal |

### Development & Testing
```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings   # 0 compiler warnings
cargo test                                  # 104/104 passing unit tests
node --check config/librechat/admin-embed.js
```
