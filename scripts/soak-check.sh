#!/usr/bin/env bash
set -Eeuo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
SAMPLES=30
INTERVAL=30
OUT_PATH="${REPO_DIR}/audit/evidence/cutover-18090-result.json"
INODE_STATUS="${INODE_STATUS:-not_checked}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --samples) SAMPLES="$2"; shift 2 ;;
    --interval) INTERVAL="$2"; shift 2 ;;
    --out) OUT_PATH="$2"; shift 2 ;;
    -h|--help)
      echo "Usage: $0 [--samples N] [--interval SEC] [--out PATH]"
      exit 0
      ;;
    *) echo "[ERROR] Unknown flag: $1"; exit 2 ;;
  esac
done

mkdir -p "$(dirname "$OUT_PATH")"
python3 - "$SAMPLES" "$INTERVAL" "$OUT_PATH" "$REPO_DIR" "$INODE_STATUS" <<'PY_SOAK'
import json, math, subprocess, sys, time
from datetime import datetime, timezone
from pathlib import Path

samples_n = int(sys.argv[1])
interval_s = float(sys.argv[2])
out_path = Path(sys.argv[3])
repo_dir = Path(sys.argv[4])
inode_status = sys.argv[5]

def sh(cmd):
    try:
        r = subprocess.run(cmd, text=True, capture_output=True, timeout=10)
        return r.stdout.strip()
    except Exception:
        return ""

def probe(url):
    out = sh(["curl", "-s", "-o", "/dev/null", "-w", "%{http_code} %{time_total}", "--max-time", "6", url])
    parts = out.split()
    code = parts[0] if parts else "000"
    try:
        ms = round(float(parts[1]) * 1000.0, 2) if len(parts) > 1 else 0.0
    except ValueError:
        ms = 0.0
    return code, ms

def unit_metrics():
    raw = sh(["systemctl", "show", "-p", "ActiveState,SubState,UnitFileState,MainPID,MemoryCurrent,NRestarts", "mcore-unified-pulse.service"])
    d = {}
    for line in raw.splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            d[k] = v
    mem_raw = d.get("MemoryCurrent", "")
    rss_mb = round(int(mem_raw) / (1024 * 1024), 2) if mem_raw.isdigit() else None
    restarts = int(d["NRestarts"]) if d.get("NRestarts", "").isdigit() else None
    return {
        "active_state": d.get("ActiveState", "unknown"),
        "sub_state": d.get("SubState", "unknown"),
        "unit_file_state": d.get("UnitFileState", "unknown"),
        "main_pid": d.get("MainPID", "0"),
        "memory_mb": rss_mb,
        "n_restarts": restarts,
    }

records = []
consec_fail = 0
max_consec_fail = 0
local_lats, pub_lats, mem_vals = [], [], []

for idx in range(1, samples_n + 1):
    lc, lm = probe("http://127.0.0.1:18091/health")
    pc, pm = probe("https://pulse.mcoreai.com/health")
    um = unit_metrics()
    local_lats.append(lm)
    pub_lats.append(pm)
    if um["memory_mb"] is not None:
        mem_vals.append(um["memory_mb"])
    ok = (lc == "200" and pc == "200" and um["active_state"] == "active")
    consec_fail = 0 if ok else consec_fail + 1
    max_consec_fail = max(max_consec_fail, consec_fail)
    records.append({
        "sample": idx,
        "utc": datetime.now(timezone.utc).isoformat(),
        "local_18091_code": lc,
        "local_18091_ms": lm,
        "public_pulse_code": pc,
        "public_pulse_ms": pm,
        "memory_mb": um["memory_mb"],
        "n_restarts": um["n_restarts"],
    })
    print(f"[SOAK {idx}/{samples_n}] local={lc}({lm}ms) public={pc}({pm}ms) mem={um['memory_mb']}MB restarts={um['n_restarts']}")
    if idx < samples_n and interval_s > 0:
        time.sleep(interval_s)

def p95(vals):
    if not vals:
        return 0.0
    s = sorted(vals)
    return s[max(0, math.ceil(0.95 * len(s)) - 1)]

neighbors = {
    "pulse_root": probe("https://pulse.mcoreai.com/")[0],
    "arena_root": probe("https://arena.mcoreai.com/")[0],
    "mcp_public": probe("https://mcp.mcoreai.com/mcp")[0],
    "console_worker": probe("https://console.shorbornoai.com/")[0],
    "legacy_18090": probe("http://127.0.0.1:18090/")[0],
    "local_mcp_18089": probe("http://127.0.0.1:18089/mcp")[0],
    "discovery_18091": probe("http://127.0.0.1:18091/api/discovery")[0],
    "overview_18091": probe("http://127.0.0.1:18091/api/overview")[0],
    "evidence_18091": probe("http://127.0.0.1:18091/api/evidence")[0],
}

final_unit = unit_metrics()
max_mem = max(mem_vals) if mem_vals else None
abort_hit = (max_consec_fail >= 2) or (max_mem is not None and max_mem > 170.0) or (final_unit["active_state"] != "active")
neighbor_ok = (
    neighbors["pulse_root"] == "200"
    and neighbors["arena_root"] == "200"
    and neighbors["mcp_public"] in ("200", "405", "406")
    and neighbors["console_worker"] == "200"
    and neighbors["legacy_18090"] == "200"
)
verdict = "FAIL" if abort_hit else ("PASS" if neighbor_ok else "WARN")

result = {
    "generated_utc": datetime.now(timezone.utc).isoformat(),
    "host": sh(["hostname"]),
    "verdict": verdict,
    "service_target": "pulse.mcoreai.com -> http://127.0.0.1:18091",
    "warm_legacy_fallback": "http://127.0.0.1:18090 (keep warm 24-48h)",
    "inode_parity": inode_status,
    "git_object_format": sh(["git", "-C", str(repo_dir), "rev-parse", "--show-object-format"]),
    "samples_collected": len(records),
    "interval_secs": interval_s,
    "max_consecutive_failures": max_consec_fail,
    "local_18091_p95_ms": p95(local_lats),
    "public_pulse_p95_ms": p95(pub_lats),
    "max_memory_mb": max_mem,
    "unit": final_unit,
    "endpoints": neighbors,
    "samples": records,
}
out_path.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
print(json.dumps({
    "verdict": verdict,
    "local_p95_ms": result["local_18091_p95_ms"],
    "public_p95_ms": result["public_pulse_p95_ms"],
    "max_memory_mb": max_mem,
    "main_pid": final_unit["main_pid"],
    "restarts": final_unit["n_restarts"],
    "endpoints": neighbors,
    "saved": str(out_path),
}, indent=2))
if verdict == "FAIL":
    raise SystemExit(1)
PY_SOAK
