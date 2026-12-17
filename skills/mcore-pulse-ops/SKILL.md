---
name: mcore-pulse-ops
description: Read-only observability, SHA-256 integrity verification, 48-hour soak checks, and gated upgrade diagnostics for MCore Unified Pulse on MCORE-FDR-AIS-001 (pulse.mcoreai.com, 127.0.0.1:18091).
---

# MCore Unified Pulse Operations Skill (`MCORE-FDR-AIS-001`)

Use this skill whenever an AI agent (Cloudflare Workers AI / `cf` CLI, MCore Terminal AI `:8200`, Gemini CLI, Claude Code, or OpenCode) inspects or validates `mcore-unified-pulse`.

## Read-Only Telemetry Endpoints
- `GET http://127.0.0.1:18091/health` (or `https://pulse.mcoreai.com/health`): liveness + `bind_addr`.
- `GET http://127.0.0.1:18091/api/live`: 20 live gates, host RAM/RSS, 7-column network map, Git/CI state, plus `snapshot_meta` (`integrity`, `autoupgrade`, `upgrade_history`, `ai_skills`, `boot_persistence`).
- `GET http://127.0.0.1:18091/api/evidence`: SBOM, Trivy, cutover, and readiness metadata.
- `GET http://127.0.0.1:18091/api/discovery`: secret-redacted file paths and modes only.

## Mandatory Safety Rules
1. Never read, print, commit, or transmit `.env` values, API tokens, or tunnel credentials.
2. Preserve Git `sha256` object format (`git rev-parse --show-object-format` must equal `sha256`).
3. Do not stop legacy `127.0.0.1:18090` before the 48-hour warm-standby soak completes and `scripts/retire-legacy-18090.sh --apply --confirm-retire-18090` is explicitly approved.
4. Incremental upgrades must pass secret scan, `cargo test --locked`, `cargo build --release --locked`, and staging verification on `127.0.0.1:18092` before swapping `:18091`.
