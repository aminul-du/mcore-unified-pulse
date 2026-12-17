#!/usr/bin/env bash
set -euo pipefail
TS=$(date +%Y%m%d_%H%M%S)
mkdir -p audit/sbom audit/evidence

if command -v trivy >/dev/null 2>&1; then
  echo "[AUDIT] Running Trivy filesystem & SBOM scan..."
  trivy fs --format cyclonedx --output "audit/sbom/sbom_${TS}.json" .
  trivy fs --severity CRITICAL,HIGH --format json --output "audit/evidence/trivy_${TS}.json" .
  echo "[AUDIT] Saved SBOM & Trivy report under audit/"
else
  echo "[WARN] trivy not installed. Native Rust scanner inside :18090 will handle fast pass."
fi
