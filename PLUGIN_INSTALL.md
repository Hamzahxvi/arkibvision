# ArkibVision — Standalone LibreChat MCP Plugin (Image & Archival AI Tools)

This repository is a **standalone, decoupled MCP (Model Context Protocol) Plugin Server** for **LibreChat**.  
LibreChat itself is **not** included in this repository — once LibreChat is set up on the Arkib Negara server, simply run this plugin service and register its `/sse` endpoint in `librechat.yaml`.

---

## 1. Quick Install on Arkib Negara Server (2 Steps)

### Step A — Start the Standalone Plugin Server

**Option 1: Docker Compose (Recommended)**
```bash
git clone https://github.com/Hamzahxvi/arkibvision.git
cd arkibvision
docker compose -f docker-compose.plugin.yml up -d --build
```

**Option 2: Native Rust Binary (Zero Docker / Zero Python)**
```bash
git clone https://github.com/Hamzahxvi/arkibvision.git
cd arkibvision
cargo build --release --bin arkib-server
./target/release/arkib-server
```

Verify the plugin server is healthy:
```bash
curl http://127.0.0.1:8005/health
```

### Step B — Register the Plugin in LibreChat (`librechat.yaml`)

Copy the snippet from [`plugin/librechat-mcp.yaml`](plugin/librechat-mcp.yaml) into the Arkib Negara server's `librechat.yaml`:

```yaml
mcpSettings:
  allowedAddresses:
    - "arkibvision-tools:8005"
    - "host.docker.internal:8005"

mcpServers:
  arkib-tools:
    type: sse
    url: "http://arkibvision-tools:8005/sse"
    timeout: 120000
    requiresOAuth: false
```

Restart LibreChat — all **21 ArkibVision Image & Archival tools** will appear automatically under `arkib-tools`.

---

## 2. Included MCP Tools (21 Tools via `/sse`)

| Category | MCP Tools |
|---|---|
| **Image Intent Router** | `arkib_choose_image_action` |
| **Biometric Face ID & Directory** | `arkib_identify_faces`, `arkib_detect_faces`, `arkib_search_identity`, `arkib_list_identities` |
| **Jawi, Ancient Scripts & OCR** | `arkib_ocr_document`, `arkib_decode_jawi`, `arkib_decode_ancient_script` |
| **Forensics & Authenticity** | `arkib_detect_authenticity`, `arkib_verify_integrity`, `arkib_analyze_image` |
| **Conservation & Image Restoration** | `arkib_assess_conservation`, `arkib_enhance_image`, `arkib_compare_before_after` |
| **Documents, Locations & Governance** | `arkib_search_documents`, `arkib_summarize_document`, `arkib_search_locations`, `arkib_request_enrollment`, `arkib_request_update_metadata`, `arkib_list_pending_requests`, `arkib_system_health` |

---

## 3. Environment Variables

| Variable | Default | Purpose |
|---|---|---|
| `ARKIB_HOST` | `0.0.0.0` | Bind address |
| `ARKIB_PORT` | `8005` | Plugin HTTP/SSE port |
| `OLLAMA_URL` | `http://127.0.0.1:11434/api/chat` | Local LLM / VLM endpoint (or GPU server endpoint) |
| `OLLAMA_VISION_MODEL` | `qwen3-vl:4b-instruct-16k` | Vision model name |
| `LIBRECHAT_URL` | `http://localhost:3080` | Server LibreChat URL (CORS allowlist) |
| `LIBRECHAT_DIR` | `../LibreChat` | Shared LibreChat folder to read uploaded chat images |

---

## 4. Built-In Standalone Web UI (`:8005/ui`) — Zero LibreChat Changes Needed!

`arkib-server` automatically serves the full **ArkibVision Workbench & Admin Portal** directly at `http://<server>:8005/ui` — **no LibreChat UI files need to be copied or edited**:
- MCP tools return clickable links (e.g. `http://<server>:8005/ui#arkib-canvas:ocr:<id>`, `#arkib-canvas:enroll:<id>`, `#arkib-canvas:compare:<id>`).
- Clicking any link in **stock vanilla LibreChat** opens the full Jawi OCR Workbench, Identity Enrollment, Before/After Comparison Studio, or Admin Portal (`http://<server>:8005/ui#arkib-admin`) directly in the browser.
- Set `ARKIB_PUBLIC_URL=http://<your-server-ip>:8005` in `docker-compose.plugin.yml` if users access the server from another machine on the LAN.
