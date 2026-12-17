# MCore Unified Pulse — Full-Stack DevOps & Sovereign Control Plane Blueprint
**Node:** `MCORE-FDR-AIS-001` | **OS:** Debian 13 | **Local Bind:** `127.0.0.1:18090`

## 1. Cloudflare DNS, Tunnels & Ingress Mappings
- **Zero Open Inbound Ports:** All public traffic enters via Cloudflare Tunnel (`ais001`) pointing to local loopback services.
- **Canonical Ingress Map:**
  - `mcp.mcoreai.com` -> `http://127.0.0.1:8000` (Unified MCP Gateway)
  - `arena.mcoreai.com` -> `http://127.0.0.1:8300` (Audio Arena / Pipecat)
  - `shorborno.ai` -> Cloud Run / Edge Worker
  - `mcoreacademy.com` -> Edge Worker + Rust/Next.js API
- **Control Plane Rule:** `127.0.0.1:18090` is **never** exposed in `ingress:` rules. Access exclusively via localhost or SSH port-forward (`ssh -L 18090:127.0.0.1:18090`).

## 2. Existing `mcore-unified-pulse` & Container Boundaries
- **Host-Native Core:** `mcore-unified-pulse` runs as an unprivileged `systemd` binary directly on Debian 13 (no Docker overhead on 4–6 GB RAM workstations).
- **Namespace / Boundary Isolation:**
  - `mcore-pulse` service has `ProtectSystem=strict`, `ReadOnlyPaths=/root /home /etc /opt /srv`, and `ReadWritePaths=/srv/mcore/mcore-unified-pulse/audit`.
  - Heavy/untrusted workloads remain isolated in `uv` `.venv` or Firecracker MicroVMs (Track 1).

## 3. Event Lease Engine & Browser Terminals
- **Event Lease Engine:** Stateful actions (rescan, service restart, tunnel reload) require a short-lived local lease token (TTL: 30s) stored in memory to prevent concurrent race conditions or accidental double-triggers.
- **Browser Terminals (`:8200` Terminal AI):** Never expose raw PTYs over unauthenticated HTTP. Proxy behind loopback JWT + lease check with full command audit logging to `audit/evidence/`.

## 4. Security, SBOMs, CI/CD & Audit Evidence
- **SBOM Generation:** Generate CycloneDX JSON SBOM on every release using `cargo cyclonedx` or `syft dir:. -o cyclonedx-json=audit/sbom/sbom.json`.
- **Trivy + Secret Gate:** Run `trivy fs --severity CRITICAL,HIGH --exit-code 1 .` alongside native regex checks in CI and locally.
- **Audit Evidence:** Timestamped JSON snapshots of discovered YAML/JSON SHA-256 drift hashes, ingress rules, and CVE counts are written to `audit/evidence/`.

## 5. Infrastructure Monitoring & Disaster Recovery (DR)
- **Monitoring:** `mcore-unified-pulse` aggregates `/proc/loadavg`, `/proc/meminfo`, Quickview (`v1.4.0`) telemetry, and concurrent service probes every 5s/15s via `/api/pulse` and SSE `/api/events`.
- **Disaster Recovery (RTO < 5 min):**
  1. Single binary backup: copy `/srv/mcore/mcore-unified-pulse/target/release/mcore-unified-pulse` and `/etc/systemd/system/mcore-unified-pulse.service`.
  2. Config DR: store sanitized ingress templates in `deploy/cloudflared/` and encrypted secrets offline.
  3. Rebuild verification: `cargo build --release --locked && systemctl restart mcore-unified-pulse`.
