# MCore Unified Pulse — Local Executive & Infrastructure Control Plane
**Node:** `MCORE-FDR-AIS-001` | **Bind:** `127.0.0.1:18090` | **Stack:** Rust + Axum + Tokio (Vendor-Native)

## 1. 2026 Q4 UI/UX Design Standards (Local Command Planes)
- **Zero-Runtime-Dependency ("Vendor-Native") Frontend:** Eliminate external CDNs, Tailwind build steps, and heavy SPA bundles. Embed semantic HTML5, CSS Custom Properties, and native Fetch/EventSource APIs directly inside the compiled Rust binary (`include_str!`) for sub-millisecond cold loads and offline resilience.
- **High-Contrast Light-Mode Corporate Palette:**
  - Canvas Background: `#F8FAFC` (Slate Off-White) | Card Surface: `#FFFFFF` with `1px solid #E2E8F0`
  - Primary Headers & Anchors: `#0A1D3B` (Corporate Navy)
  - Healthy / Verified States: `#0F3C5F` / `#1F6F3D` (Deep Emerald)
  - Sovereign Accents & Borders: `#D4AF37` (Metallic Gold)
- **Bento-Grid Telemetry & Progressive Disclosure:** Present high-signal KPIs at the top, a dense filterable service matrix in the center, and collapsible event/log drawers at the bottom—keeping 100% of critical infrastructure state visible without scrolling.
- **Modular Multi-Page Readiness:** Structure navigation via a persistent left-rail sidebar (`Overview`, `MCP & AI`, `Security & BGP`, `Systemd & Logs`) backed by clean client-side view switching or Axum HTML partials (`htmx`/native `fetch`) so expanding into multi-page modules requires zero architectural rewrites.

## 2. Four-Tier Layout Architecture
1. **Tier 1 — Executive Identity & Attestation Header:** Displays Node ID (`MCORE-FDR-AIS-001`), OS/Kernel status, Cloudflare Tunnel (`ais001`) state, last sync timestamp, and manual/auto polling controls (`5s` / `15s` / `Paused`).
2. **Tier 2 — KPI Summary Strip (4 Cards):**
   - *Active Services:* Ratio of healthy local systemd/API endpoints vs. total registered services.
   - *Aggregate Latency:* Average response time across local loopback ports (`:8000`, `:8100`, `:8200`, `:8899`, `:6333`).
   - *Host Telemetry:* Live CPU load average, RAM usage, and Quickview (`v1.4.0`) bus status.
   - *Defense & Edge Posture:* Active `mcore-aisec-defense` status and Cloudflare edge verification.
3. **Tier 3 — Unified Service & Domain Matrix:** Concurrent health table grouping local ports, public domains (`mcp.mcoreai.com`, `shorborno.ai`, `mcoreacademy.com`), latency badges (`ms`), HTTP status codes, and quick-action triggers.
4. **Tier 4 — Live Event & Attestation Drawer:** Collapsible bottom console streaming timeout alerts, systemd state transitions, and probe diagnostics.

## 3. Speed & Reliability Engineering (Rust / Axum)
- **Concurrent Backend Aggregation:** Browser never polls services directly (eliminating CORS errors and browser connection limits). Axum executes `futures::future::join_all` across all endpoints with a strict `1500ms` per-probe timeout (`reqwest::Client`), returning a single unified JSON payload at `/api/pulse`.
- **Graceful Degradation:** Unreachable or sleeping services (e.g., Colab Bridge `:8899`) immediately resolve to `OFFLINE / STANDBY` within `1.5s` instead of stalling UI hydration.
- **Local Loopback Isolation:** Bind strictly to `127.0.0.1:18090` with `X-Frame-Options: DENY` and `Content-Security-Policy: default-src 'self' 'unsafe-inline'` so your local control plane cannot be probed from external interfaces.
