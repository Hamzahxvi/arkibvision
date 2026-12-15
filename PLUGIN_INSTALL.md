# ArkibVision — Standalone LibreChat MCP Plugin (Image & Archival AI Tools)

This repository is a **standalone, decoupled MCP (Model Context Protocol) Plugin Server** for **LibreChat**.  
LibreChat itself is **not** included in this repository — once LibreChat is set up on the Arkib Negara server, simply run this plugin service and register its `/sse` endpoint in LibreChat.

---

## 1. Quick Install on Arkib Negara Server (2 Steps)

### Step A — Start the Standalone Plugin Server

**Option 1: Native Server Binary (No Docker)**
```bash
git clone https://github.com/Hamzahxvi/arkibvision.git
cd arkibvision
cargo build --release --bin arkib-server
./target/release/arkib-server        # Linux / macOS
# .\target\release\arkib-server.exe  # Windows
```

**Option 2: Docker Compose (Optional)**
```bash
git clone https://github.com/Hamzahxvi/arkibvision.git
cd arkibvision
docker compose -f docker-compose.plugin.yml up -d --build
```

Verify the plugin server is healthy:
```bash
curl http://127.0.0.1:8005/health
```
*(Note: Ensure the `models/` folder containing the ONNX models is placed in `arkibvision/models/` since large binary model files are excluded from Git.)*

---

### Step B — Connect to LibreChat

#### Method 1: Via `librechat.yaml` (Recommended for all users on server)
Copy the snippet from [`plugin/librechat-mcp.yaml`](plugin/librechat-mcp.yaml) into the server's `librechat.yaml`, then restart LibreChat:

```yaml
mcpSettings:
  allowedDomains:
    - "http://127.0.0.1:8005"
    - "http://localhost:8005"
  allowedAddresses:
    - "127.0.0.1:8005"
    - "localhost:8005"

mcpServers:
  arkib-tools:
    type: sse
    url: "http://127.0.0.1:8005/sse"   # Use http://<server-ip>:8005/sse if on a different host
    timeout: 120000
    requiresOAuth: false
```

#### Method 2: Via LibreChat UI (`MCP Servers` → `+ Add MCP`)
1. First add `mcpSettings.allowedDomains` / `allowedAddresses` (above) in `librechat.yaml` and restart LibreChat so localhost / `host.docker.internal` is permitted.
2. In LibreChat sidebar → **MCP Servers** → **`+ Add MCP`**:
   - **Name:** Pick any meaningful name from the table below (or `ArkibVision All-in-One`)
   - **MCP Server URL:** Pick the all-in-one `/sse` OR any standalone scoped `/mcp/<domain>/sse` URL below
   - **Transport:** `SSE`
   - **Authentication:** `None (Auto-detect)`
   - Tick **`I trust this application`** → click **`Create`**.

---

## 2. Standalone Scoped MCP Endpoints (or All-in-One `/sse`)

Query `GET http://127.0.0.1:8005/mcp` anytime for the live JSON directory. *(For Docker LibreChat, replace `127.0.0.1` with `host.docker.internal`.)*

| Standalone MCP Server Name | MCP Server URL (`SSE`) | Tools Exposed |
| :--- | :--- | :--- |
| **ArkibVision All-in-One** | `http://127.0.0.1:8005/sse` | All 21 tools |
| **ArkibVision Document OCR** | `http://127.0.0.1:8005/mcp/document-ocr/sse` | `arkib_ocr_document`, `arkib_summarize_document` |
| **ArkibVision Jawi & Malay HTR** | `http://127.0.0.1:8005/mcp/jawi-htr/sse` | `arkib_decode_jawi`, `arkib_ocr_document` |
| **ArkibVision Face Biometrics** | `http://127.0.0.1:8005/mcp/face-biometrics/sse` | `arkib_identify_faces`, `arkib_search_identity`, `arkib_list_identities`, `arkib_request_enrollment` |
| **ArkibVision Scene & Object Vision** | `http://127.0.0.1:8005/mcp/scene-vision/sse` | `arkib_analyze_image`, `arkib_search_locations`, `arkib_choose_image_action` |
| **ArkibVision Image Restoration** | `http://127.0.0.1:8005/mcp/image-restoration/sse` | `arkib_enhance_image`, `arkib_assess_conservation`, `arkib_compare_before_after` |
| **ArkibVision DBP Malay Translator** | `http://127.0.0.1:8005/mcp/dbp-translator/sse` | `arkib_translate_dbp` |
| **ArkibVision Media Forensics** | `http://127.0.0.1:8005/mcp/media-forensics/sse` | `arkib_detect_authenticity`, `arkib_verify_integrity` |
| **ArkibVision Archive Catalog** | `http://127.0.0.1:8005/mcp/archive-catalog/sse` | `arkib_search_documents`, `arkib_list_pending_requests`, `arkib_request_update_metadata`, `arkib_system_health` |

### Optional: Install `budaya-lab/Jawi-OCR-Qwen-v2` Locally in Ollama
```powershell
.\scripts\setup_jawi_ocr_qwen_v2.ps1
```
Once `jawi-ocr-qwen-v2:latest` appears in `ollama list`, ArkibVision automatically detects and uses it as the Stage 6 Jawi OCR suggestion engine.

---

## 3. Environment Variables

| Variable | Default | Purpose |
|---|---|---|
| `ARKIB_HOST` | `0.0.0.0` | Bind address |
| `ARKIB_PORT` | `8005` | Plugin HTTP/SSE port |
| `ARKIB_PUBLIC_URL` | `http://localhost:8005` | Public base URL used for clickable `/ui` links in chat |
| `OLLAMA_URL` | `http://127.0.0.1:11434/api/chat` | Local LLM / VLM endpoint (or GPU server endpoint) |
| `OLLAMA_VISION_MODEL` | `qwen3-vl:4b-instruct-16k` | Vision model name |
| `ARKIB_TRANSLATE_MODEL` | *(fallback: `OLLAMA_VISION_MODEL`)* | Dedicated `ms-MY` translation model (e.g. `translategemma:4b` or `translategemma:12b`) |
| `ARKIB_TRANSLATE_URL` | *(fallback: `OLLAMA_URL`)* | Dedicated translation endpoint (Ollama or OpenAI-compatible GPU server) |
| `FASTTEXT_LID_MODEL` | *(optional)* | Path to FastText `lid.176.bin` for Indonesian leakage detection (`__label__id > 0.35`) |
| `ARKIB_PYMUPDF_URL` | *(strict OCR)* | PyMuPDF (`fitz`) 300 DPI PDF-to-PNG & native text gate service URL |
| `ARKIB_PYMUPDF_SEARCHABLE_PDF_URL` | *(optional Stage 8)* | PyMuPDF service URL to build invisible-text Searchable PDF from OCR/HTR records |
| `DOCLAYOUT_YOLO_ONNX_PATH` | `models/doclayout_yolo.onnx` | Optional DocLayout-YOLO / YOLOv8n ONNX zone detector (`main_jawi / marginalia / seal / rubrication / damage`) |
| `ARKIB_IMAGEMAGICK_BIN` | `magick` | ImageMagick CLI binary for mandatory OCR & HTR pre-processing (`-auto-orient -deskew 40% -normalize`) |
| `ARKIB_PADDLEOCR_URL` | *(strict OCR)* | Track A PaddleOCR (PP-OCRv5/v6) HTTP service URL for printed Rumi/tables |
| `ARKIB_PADDLEOCR_JAWI_URL` | *(strict OCR)* | Track B PaddleOCR Arabic/Jawi HTTP service URL for printed Jawi |
| `ARKIB_KRAKEN_URL` | *(strict HTR)* | Track C Kraken `blla` + CRNN HTTP service URL for handwritten manuscripts |
| `ARKIB_KRAKEN_JAWI_MODEL` | `jawi_classical_rtl.mlmodel` | RTL Kraken CRNN checkpoint for Jawi / Classical Malay manuscripts |
| `ARKIB_KRAKEN_RUMI_MODEL` | *(optional)* | LTR Kraken CRNN checkpoint for Rumi / Colonial cursive manuscripts |
| `ARKIB_HTR_LINE_HEIGHT` | `64` | Normalized dewarped line-strip height in px (`48` or `64`) |
| `ARKIB_HTR_CONF_THRESHOLD` | `0.75` | Per-line confidence gate below which Stage 5 GPU VLM fallback triggers |
| `ARKIB_JAWI_VLM_MODEL` | *(optional)* | Stage 5 low-confidence GPU Jawi VLM (e.g. `budaya-lab/Jawi-OCR-Qwen-v2`) |
| `CODEFORMER_ONNX_PATH` | `models/codeformer.onnx` | Optional CodeFormer ONNX model for `face_restore` mode (YuNet-gated portraits only) |
| `ARKIB_CODEFORMER_WEIGHT` | `0.75` | CodeFormer fidelity weight (`0.50–0.95`; higher preserves archival facial identity) |
| `LIBRECHAT_URL` | `http://localhost:3080` | Server LibreChat URL (CORS allowlist) |
| `LIBRECHAT_DIR` | `../LibreChat` | Shared LibreChat folder to read uploaded chat images |

---

## 4. Built-In Standalone Web UI (`:8005/ui`) — Zero LibreChat Changes Needed!

`arkib-server` automatically serves the full **ArkibVision Workbench & Admin Portal** directly at `http://<server>:8005/ui` — **no LibreChat UI files need to be copied or edited**:
- MCP tools return clickable links (e.g. `http://<server>:8005/ui#arkib-canvas:ocr:<id>`, `#arkib-canvas:enroll:<id>`, `#arkib-canvas:compare:<id>`).
- Clicking any link in **stock vanilla LibreChat** opens the full Jawi OCR Workbench, Identity Enrollment, Before/After Comparison Studio, or Admin Portal (`http://<server>:8005/ui#arkib-admin`) directly in the browser.
- Set `ARKIB_PUBLIC_URL=http://<your-server-ip>:8005` if users access the server from another machine on the LAN.
