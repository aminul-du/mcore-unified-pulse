# Security Policy

## Local Control Plane Posture
- `mcore-unified-pulse` binds strictly to loopback (`127.0.0.1:18091`) and must not be exposed directly on public ingress rules.
- Discovered YAML/JSON configs are scanned read-only with secret values redacted before serialization.
- Vulnerability & SBOM evidence is tracked under `audit/evidence/` and `audit/sbom/`.

## Reporting
Report security issues privately to `aminul@meticulouscore.com`.
