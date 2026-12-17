# Phase 3 Post-Retirement Plan — `mcore-unified-pulse`

Execute **only after** `scripts/retire-legacy-18090.sh --apply --confirm-retire-18090` completes cleanly following the 48-hour warm-standby soak on `mcore-unified-pulse.service` (`127.0.0.1:18091`).

## 1. Environment Variable Contract (`PULSE_MODE` + Optional `LEGACY_PULSE_URL`)
- `PULSE_MODE` (`shadow` | `active-warm-fallback` | `production`; default `active-warm-fallback` until `:18090` is retired, then `production`).
- `LEGACY_PULSE_URL`: treat empty or unset as `None` (no outbound HTTP calls, no timeouts, no false red cards).
- `PULSE_BIND=127.0.0.1:18091` (publicly routed via `pulse.mcoreai.com` on tunnel `391d621e-508e-428d-8a14-452db9e825e8`).

## 2. Mode-Driven Banner & Overview Matrix
| `PULSE_MODE` | Top Banner Text & Accent | `:18090` Card Behavior |
| :--- | :--- | :--- |
| `shadow` | `SHADOW MODE (127.0.0.1:18091) \| LEGACY UPSTREAM (127.0.0.1:18090 READ-ONLY)` (Gold `#D4AF37`) | Probes `LEGACY_PULSE_URL` with 3s timeout |
| `active-warm-fallback` | `ACTIVE PRODUCTION (pulse.mcoreai.com → :18091) \| WARM FALLBACK (:18090)` (Deep Emerald `#0F3C5F`) | Probes `:18090` as warm standby |
| `production` | `PRODUCTION (pulse.mcoreai.com → :18091) \| LEGACY :18090 RETIRED` (Emerald Green `#1F6F3D`) | Skips TCP/HTTP probe; displays `retired` cleanly |

## 3. File-by-File Cleanup Checklist
1. `src/main.rs`: parse `PULSE_MODE` and `LEGACY_PULSE_URL: Option<String>` (empty string normalized to `None`); return `mode` and `legacy_state` on `GET /health`.
2. `src/routes/overview.rs`: guard the legacy HTTP fetch behind `if let Some(url) = &state.legacy_pulse_url`; emit `{"status": "retired", "url": null}` when unset; retain live probes for `5176`, `5177`, `8000`, `8100`, `18089` (`/mcp`), and `18091`.
3. `src/ui.rs`: read `mode` from `/health` or `/api/overview` to switch the light-mode banner dynamically (`#0A1D3B` Navy, `#0F3C5F` / `#1F6F3D` Emerald, `#D4AF37` Gold); hide stale `:18090` latency charts when `legacy_state == "retired"`; display `audit/evidence/network-map.json` and `all-3-audit-report.json` summary cards cleanly.
4. `src/routes/discovery.rs`: keep secret-redacted metadata bounds intact; if `mcore-unified-pulse.service` sets `ProtectHome=yes`, display a clear `"skipped (ProtectHome hardened)"` note in the UI instead of an empty count.
5. `deploy/systemd/mcore-unified-pulse.service`: set `Environment=PULSE_MODE=production` and remove `Environment=LEGACY_PULSE_URL=...` (after retiring `:18090`).
6. `docs/ARCHITECTURE.md` & `docs/DR-ROLLBACK.md`: mark legacy `:18090` as decommissioned, archive snapshot path under `audit/cutover/retire_18090_<TS>/`, and keep `scripts/retire-legacy-18090.sh --restore` documented.

## 4. Zero-Outage Deployment Gate (Stage on `:18092` First)
1. Pass `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked` (including new unit test for `LEGACY_PULSE_URL=""` returning `retired` without network I/O), and `cargo build --release --locked`.
2. Launch candidate binary ephemerally with `PULSE_BIND=127.0.0.1:18092 PULSE_MODE=production LEGACY_PULSE_URL="" ./target/release/mcore-unified-pulse` and assert HTTP 200 on `/`, `/health`, `/api/overview`, `/api/discovery`, and `/api/evidence` with `"legacy_state":"retired"`.
3. Stop ephemeral `:18092`, then restart `mcore-unified-pulse.service` on `:18091` only during a short check window and run `./scripts/soak-check.sh --samples 10 --interval 5`.
4. Tag `v0.2.0-pulse-production` on `main` (SHA-256 preserved) once `ci.yml` passes green.
