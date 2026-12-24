# ArkibVision — Handover Guide (2en Apps)

Concise operational handover guide for running, maintaining, and demonstrating **ArkibVision** — an on-premise, Pure-Rust archival intelligence, biometric identity, and multilingual OCR/Jawi orchestration server connected to LibreChat and local Ollama models.

---

## Architecture Overview

```text
LibreChat (:3080)
  ├── OpenAI-compatible chat (/v1/chat/completions)
  └── MCP SSE tools (/sse, /mcp/<domain>/sse)
          │
          ▼
ArkibVision Pure-Rust Orchestrator (arkib-server, :8005)
  ├── SQLite WAL database (entity_relations cross-entity links)
  ├── Privacy & Guest fail-closed visibility gate (public_archive only)
  ├── Biometrics (YuNet + MobileFaceNet), OCR, Jawi HTR & DBP translation
  └── Zero-PII audit reference generator (AV-MMDD-NNNN)
          │
          ▼
Ollama (:11434) — local VLM: qwen3-vl:4b-instruct-16k
```

- **Backend:** Pure-Rust (`arkib-server`, `#![forbid(unsafe_code)]`, Axum + Tokio + bundled SQLite) listening on `http://127.0.0.1:8005`.
- **Relational Graph:** SQLite in **WAL mode** with the `entity_relations` table linking people, places, and archival documents/events.
- **Frontend:** **LibreChat** on `http://localhost:3080`, wired to `:8005` via OpenAI-compatible `/v1` and MCP SSE endpoints.
- **Local Model:** `qwen3-vl:4b-instruct-16k` served locally via **Ollama** on `http://127.0.0.1:11434` (no external cloud inference required for core orchestration).

---

## Run, Rebuild & Test

| Task | Command |
| :--- | :--- |
| **One-click demo startup & health check** | `.\start-arkib.ps1` |
| **Rebuild release binary** | `cargo build --release` |
| **Run unit & integration tests** | `cargo test` |
| **Full stack launcher (Docker + Ollama + server)** | `start.bat` (stop via `stop.bat`) |

`.\start-arkib.ps1`:
- Checks `http://127.0.0.1:8005/health` for HTTP `200`; does **not** restart an already healthy server.
- If `:8005` is down, starts `target\release\arkib-server.exe` in the background and waits up to 15s for HTTP `200`.
- Verifies **LibreChat** (`:3080`) and **Ollama** (`:11434`) reachability and prints a green/red status summary.

Optional quality checks before committing:
```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

---

## Privacy & Governance Model

- **Guest fail-closed `public_archive`-only rule:**
  - Every entity visibility lookup defaults to `"restricted"` unless explicitly set to `"public_archive"`.
  - For `entity_relations` links, **the relation row itself and both endpoint entities** must resolve to `"public_archive"` before appearing in Guest responses.
  - Queries for non-public / restricted records from a Guest session receive a polite, scope-bounded response rather than leaking existence or details.
- **Staff vs. Guest access:**
  - **Staff** (authenticated Admin Portal / API key in `.arkib_admin_key`) can inspect, enroll, edit, and query both `restricted` and `public_archive` records.
  - **Guest** sessions (public LibreChat usage) are strictly limited to `public_archive` content.
- **Zero-PII `AV-` audit codes:**
  - Escalation/review states (e.g., restricted or sensitive Guest matches) generate a short human-readable reference code formatted as `AV-MMDD-NNNN` for staff follow-up without exposing names, portraits, or PII.
  - Non-escalation responses do **not** emit `AV-` codes.

---

## Staff Enrollment & Additive Merdeka 1957 Seed

### Enrolling New People & Portraits (Staff)
1. **Admin Portal (recommended):** Sign in with the admin key (`.arkib_admin_key`) via the integrated Admin Portal routes on `:8005` to add profiles, upload portraits, manage visibility (`restricted` vs. `public_archive`), and link entities.
2. **CLI Batch Enrollment:**
   ```powershell
   .\target\release\arkib-server.exe --enroll-dir <path\to\portraits_dir>
   .\target\release\arkib-server.exe --reindex-faces
   ```
   Newly enrolled people remain non-public (`restricted`) by default until staff explicitly publish them as `public_archive`.

### Additive Merdeka 1957 Seed
`seed_merdeka_1957_cluster` (`src/relations.rs`) runs idempotently and is **strictly additive (ADD-ONLY)**: it never deletes or overwrites existing enrolled people, locations, documents, or links (`INSERT OR IGNORE` / skip-if-present).

Seeded `public_archive` records:
- **People:** Tunku Abdul Rahman Putra Al-Haj, Tun Abdul Razak Hussein, Tun H.S. Lee.
- **Places:** Stadium Merdeka (Kuala Lumpur), Padang Kelab Selangor (Kuala Lumpur), King's House (Kuala Lumpur), Lancaster House (London).
- **Documents / Events:** Independence Agreement (18 Feb 1956), Federation of Malaya Agreement (5 Aug 1957), Proclamation of Independence (31 Aug 1957), Formation of Arkib Negara Malaysia (1 Dec 1957).

---

## Quick Demo Prompt Checklist (EN & BM)

### English (EN)
- [ ] **Public archive lookup:** *"Who proclaimed independence at Stadium Merdeka on 31 August 1957?"*
- [ ] **Cross-entity relation check:** *"How are Tun Abdul Razak Hussein and Lancaster House connected in the Merdeka 1957 archive?"*
- [ ] **Document lineage:** *"Summarize the Federation of Malaya Agreement (5 August 1957) and who signed it."*
- [ ] **Guest privacy boundary:** Ask about a non-public / restricted staff-enrolled person — confirm a polite scope-bounded response with **no** private details leaked.
- [ ] **Off-topic guard:** *"Give me a chocolate cake recipe."* — confirm clean off-topic handling without leaking raw JSON or citations.
- [ ] **Portrait / escalation check (optional):** Upload a portrait in Guest mode — confirm escalation emits a zero-PII `AV-MMDD-NNNN` code only when escalation is required.

### Bahasa Melayu (BM)
- [ ] **Carian arkib awam:** *"Siapakah yang mengisytiharkan kemerdekaan di Stadium Merdeka pada 31 Ogos 1957?"*
- [ ] **Hubungan entiti silang:** *"Apakah kaitan antara Tun H.S. Lee dengan Perjanjian Kemerdekaan 18 Februari 1956?"*
- [ ] **Sejarah institusi:** *"Terangkan penubuhan Arkib Negara Malaysia pada 1 Disember 1957."*
- [ ] **Sempadan privasi Tetamu:** Tanya tentang individu berstatus `restricted` — sahkan jawapan bersempadan yang sopan tanpa mendedahkan maklumat peribadi.
- [ ] **Tapisan luar topik:** *"Berikan resipi kek coklat."* — sahkan sistem kekal dalam skop arkib tanpa memaparkan JSON mentah.

---

## Key Endpoints

- `GET /health` — Server health status
- `GET /mcp` — Live JSON directory of MCP SSE routes & tools
- `GET /v1/live-trace` — Real-time execution trace
- `POST /v1/chat/completions` — OpenAI-compatible orchestration endpoint
