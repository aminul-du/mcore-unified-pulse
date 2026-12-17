#!/usr/bin/env bash
set -Eeuo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
CUTOVER_DIR="${REPO_DIR}/audit/cutover"
TS="$(date +%Y%m%d_%H%M%S)"
TARGET_USER="mcoreai"
TARGET_GROUP="mcoreai"

if [[ "${EUID}" -eq 0 ]]; then
  run_priv() { "$@"; }
else
  run_priv() { sudo "$@"; }
fi

http_code() {
  local code
  code="$(curl -s -o /dev/null -w '%{http_code}' --max-time 6 "$1" 2>/dev/null || true)"
  echo "${code:-000}"
}

detect_cfg() {
  local cfg=""
  # Prefer the live config path referenced by a running cloudflared process
  local pid cmdline token prev=""
  while read -r pid; do
    [[ -r "/proc/${pid}/cmdline" ]] || continue
    prev=""
    while IFS= read -r -d '' token; do
      if [[ "$prev" == "--config" && -f "$token" && "$token" == *mcore-ai-plane* ]]; then
        echo "$token"
        return 0
      fi
      if [[ "$token" == --config=*mcore-ai-plane* ]]; then
        cfg="${token#--config=}"
        if [[ -f "$cfg" ]]; then
          echo "$cfg"
          return 0
        fi
      fi
      prev="$token"
    done < <(run_priv cat "/proc/${pid}/cmdline" 2>/dev/null || true)
  done < <(pgrep -x cloudflared 2>/dev/null || true)

  # Fallback filesystem lookup
  cfg="$(run_priv find /etc/cloudflared /root/.cloudflared /home/mcoreai/.cloudflared /srv/mcore /opt/mcore -maxdepth 4 -type f -name 'mcore-ai-plane*.y*ml' 2>/dev/null | head -n 1 || true)"
  if [[ -n "$cfg" && -f "$cfg" ]]; then
    echo "$cfg"
    return 0
  fi
  return 1
}

detect_owner_unit() {
  local cfg="$1"
  local cfg_base pid cgroup unit
  cfg_base="$(basename "$cfg")"

  # 1. Check cgroup of running cloudflared process referencing this config
  while read -r pid; do
    if run_priv tr '\0' ' ' < "/proc/${pid}/cmdline" 2>/dev/null | grep -qF "$cfg_base"; then
      cgroup="$(run_priv cat "/proc/${pid}/cgroup" 2>/dev/null || true)"
      unit="$(echo "$cgroup" | sed -nE 's|.*/([A-Za-z0-9_.@-]+\.service)$|\1|p' | head -n 1 || true)"
      if [[ -n "$unit" ]]; then
        echo "SYSTEMD:${unit}:${pid}"
        return 0
      fi
      echo "STANDALONE:NONE:${pid}"
      return 0
    fi
  done < <(pgrep -x cloudflared 2>/dev/null || true)

  # 2. Fallback: inspect active/loaded systemd cloudflared units referencing the config
  while read -r unit; do
    [[ -n "$unit" ]] || continue
    if systemctl cat "$unit" --no-pager 2>/dev/null | grep -qF "$cfg_base"; then
      echo "SYSTEMD:${unit}:NONE"
      return 0
    fi
  done < <(systemctl list-unit-files --type=service --no-legend 2>/dev/null | awk '/cloudflared|tunnel/{print $1}')

  echo "UNKNOWN:NONE:NONE"
  return 0
}

get_pulse_port() {
  local cfg="$1"
  run_priv python3 - "$cfg" <<'PY_GETPORT'
import re, sys
from pathlib import Path
text = Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
in_pulse = False
for line in text.splitlines():
    if re.match(r'^\s*(?:-\s*)?hostname:\s*[\'"]?pulse\.mcoreai\.com[\'"]?\s*(?:#.*)?$', line):
        in_pulse = True
        continue
    if in_pulse:
        m = re.match(r'^\s*(?:-\s*)?service:\s*[\'"]?https?://[^:/\'"]+:(\d+)', line)
        if m:
            print(m.group(1))
            raise SystemExit(0)
        if re.match(r'^\s*(?:-\s*)?hostname:|^\s*-\s*service:', line):
            in_pulse = False
print("UNKNOWN")
PY_GETPORT
}

rewrite_pulse_port() {
  local cfg="$1"
  local new_port="$2"
  run_priv python3 - "$cfg" "$new_port" <<'PY_REWRITE'
import re, sys
from pathlib import Path
cfg = Path(sys.argv[1])
target_port = sys.argv[2]
lines = cfg.read_text(encoding="utf-8").splitlines(keepends=True)
out = []
in_pulse = False
matched = 0
changed = 0
for line in lines:
    if re.match(r'^\s*(?:-\s*)?hostname:\s*[\'"]?pulse\.mcoreai\.com[\'"]?\s*(?:#.*)?\r?\n?$', line):
        in_pulse = True
        out.append(line)
        continue
    if in_pulse:
        m = re.match(r'^(\s*(?:-\s*)?service:\s*[\'"]?https?://(?:127\.0\.0\.1|localhost|0\.0\.0\.0):)(\d+)([\'"]?\s*(?:#.*)?\r?\n?)$', line)
        if m:
            matched += 1
            if m.group(2) != target_port:
                out.append(f"{m.group(1)}{target_port}{m.group(3)}")
                changed += 1
            else:
                out.append(line)
            in_pulse = False
            continue
        if re.match(r'^\s*(?:-\s*)?hostname:|^\s*-\s*service:', line):
            in_pulse = False
    out.append(line)
if matched != 1:
    raise SystemExit(f"Expected exactly 1 pulse.mcoreai.com local origin rule, found {matched}")
if changed:
    cfg.write_text("".join(out), encoding="utf-8")
print(f"MATCHED={matched} CHANGED={changed}")
PY_REWRITE
}

find_legacy_backup() {
  local explicit="${1:-}"
  if [[ -n "$explicit" && -f "$explicit" ]]; then
    echo "$explicit"
    return 0
  fi
  local bak
  while read -r bak; do
    [[ -f "$bak" ]] || continue
    if [[ "$(get_pulse_port "$bak")" == "18090" ]]; then
      echo "$bak"
      return 0
    fi
  done < <(ls -1t "${CUTOVER_DIR}"/rollback_*/mcore-ai-plane*.bak 2>/dev/null || true)
  return 1
}

MODE="dry-run"
CONFIRM=0
ROLLBACK_FILE=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run) MODE="dry-run"; shift ;;
    --apply) MODE="apply"; shift ;;
    --confirm-cutover) CONFIRM=1; shift ;;
    --rollback)
      MODE="rollback"
      if [[ $# -ge 2 && "${2}" != --* ]]; then
        ROLLBACK_FILE="$2"
        shift 2
      else
        shift
      fi
      ;;
    -h|--help)
      echo "Usage: $0 [--dry-run] | [--apply --confirm-cutover] | [--rollback [backup_file]]"
      exit 0
      ;;
    *)
      echo "[ERROR] Unknown argument: $1"
      exit 2
      ;;
  esac
done

CFG="$(detect_cfg)" || { echo "[ERROR] Could not locate mcore-ai-plane.yml"; exit 1; }
OWNER_INFO="$(detect_owner_unit "$CFG")"
OWNER_MODE="${OWNER_INFO%%:*}"
REST="${OWNER_INFO#*:}"
UNIT_NAME="${REST%%:*}"
TUNNEL_PID="${REST#*:}"
CUR_PORT="$(get_pulse_port "$CFG")"
LEGACY_BAK="$(find_legacy_backup "$ROLLBACK_FILE" || true)"

echo "[INFO] REPO_DIR=${REPO_DIR}"
echo "[INFO] CONFIG=${CFG} (pulse.mcoreai.com -> port ${CUR_PORT})"
echo "[INFO] OWNER_MODE=${OWNER_MODE} | UNIT=${UNIT_NAME} | PID=${TUNNEL_PID}"
echo "[INFO] LEGACY_18090_BAK=${LEGACY_BAK:-NONE}"

if [[ "$MODE" == "dry-run" ]]; then
  echo "[DRY-RUN] Shadow :18091/health -> HTTP $(http_code http://127.0.0.1:18091/health)"
  echo "[DRY-RUN] Legacy :18090/       -> HTTP $(http_code http://127.0.0.1:18090/)"
  echo "[DRY-RUN] MCP    :18089/       -> HTTP $(http_code http://127.0.0.1:18089/)"
  echo "[DRY-RUN] Validating config (correct flag order)..."
  run_priv cloudflared tunnel --config "$CFG" ingress validate
  echo "[DRY-RUN] Restart action that --apply will execute:"
  if [[ "$OWNER_MODE" == "SYSTEMD" ]]; then
    echo "  sudo systemctl restart ${UNIT_NAME}"
  else
    echo "  [HOLD] Tunnel process is ${OWNER_MODE} (PID ${TUNNEL_PID}) — automatic restart blocked to protect arena/mcp."
  fi
  echo "[DRY-RUN] To apply cutover: ${SCRIPT_DIR}/cutover-18090.sh --apply --confirm-cutover"
  exit 0
fi

if [[ "$MODE" == "rollback" ]]; then
  [[ -n "$LEGACY_BAK" && -f "$LEGACY_BAK" ]] || { echo "[ERROR] No :18090 backup file found under ${CUTOVER_DIR}"; exit 1; }
  echo "[ROLLBACK] Restoring ${LEGACY_BAK} -> ${CFG}"
  run_priv cp -a "$LEGACY_BAK" "$CFG"
  run_priv cloudflared tunnel --config "$CFG" ingress validate
  if [[ "$OWNER_MODE" == "SYSTEMD" ]]; then
    run_priv systemctl restart "$UNIT_NAME"
    sleep 2
  else
    echo "[WARN] Config restored to :18090, but tunnel owner is ${OWNER_MODE} (PID ${TUNNEL_PID}); restart that tunnel process manually to reload."
    exit 1
  fi
  L18090="$(http_code http://127.0.0.1:18090/)"
  PPULSE="$(http_code https://pulse.mcoreai.com/)"
  echo "[ROLLBACK] LOCAL_18090=${L18090} | PUBLIC_PULSE=${PPULSE}"
  [[ "$L18090" == "200" && "$PPULSE" == "200" ]] || exit 1
  echo "[ROLLBACK] Completed cleanly."
  exit 0
fi

# MODE == apply
if [[ "$CONFIRM" -ne 1 ]]; then
  echo "[REFUSED] --apply requires explicit --confirm-cutover"
  exit 2
fi

if [[ "$OWNER_MODE" != "SYSTEMD" ]]; then
  echo "[HOLD] Tunnel owning ${CFG} is ${OWNER_MODE} (PID ${TUNNEL_PID}). Refusing blind restart so arena.mcoreai.com and mcp.mcoreai.com stay safe."
  echo "[INFO] Running process cmdline (redacted):"
  [[ "$TUNNEL_PID" != "NONE" ]] && run_priv tr '\0' ' ' < "/proc/${TUNNEL_PID}/cmdline" | sed -E 's/(--token[= ])[^[:space:]]+/\1[REDACTED]/g' || true
  echo ""
  exit 3
fi

S18091="$(http_code http://127.0.0.1:18091/health)"
S18090="$(http_code http://127.0.0.1:18090/)"
if [[ "$S18091" != "200" ]]; then
  echo "[ABORT] Shadow :18091/health returned HTTP ${S18091} (expected 200)."
  exit 1
fi
if [[ "$S18090" != "200" ]]; then
  echo "[ABORT] Legacy :18090/ returned HTTP ${S18090} (expected 200)."
  exit 1
fi

# Save timestamped backup (preserving original :18090 snapshot separately)
BAK_DIR="${CUTOVER_DIR}/rollback_${TS}"
mkdir -p "$BAK_DIR"
BAK_FILE="${BAK_DIR}/$(basename "$CFG").bak"
run_priv cp -a "$CFG" "$BAK_FILE"
run_priv chown "${TARGET_USER}:${TARGET_GROUP}" "$BAK_FILE" 2>/dev/null || true
echo "[BACKUP] Saved ${BAK_FILE} (port=${CUR_PORT})"

# Determine rollback target file (prefer canonical :18090 backup if live file was already at :18091)
RESTORE_SRC="$BAK_FILE"
if [[ "$CUR_PORT" != "18090" && -n "$LEGACY_BAK" && -f "$LEGACY_BAK" ]]; then
  RESTORE_SRC="$LEGACY_BAK"
fi

echo "[PATCH] Updating only pulse.mcoreai.com -> port 18091..."
if ! rewrite_pulse_port "$CFG" "18091"; then
  echo "[ABORT] Rewrite failed; restoring ${BAK_FILE}"
  run_priv cp -a "$BAK_FILE" "$CFG"
  exit 1
fi

echo "[VALIDATE] cloudflared tunnel --config ${CFG} ingress validate"
if ! run_priv cloudflared tunnel --config "$CFG" ingress validate; then
  echo "[ABORT] Ingress validation failed; restoring ${BAK_FILE}"
  run_priv cp -a "$BAK_FILE" "$CFG"
  exit 1
fi

echo "[RESTART] systemctl restart ${UNIT_NAME} (reload not supported on cloudflared)"
if ! run_priv systemctl restart "$UNIT_NAME"; then
  echo "[AUTO-ROLLBACK] Restart failed; restoring ${RESTORE_SRC}"
  run_priv cp -a "$RESTORE_SRC" "$CFG"
  run_priv systemctl restart "$UNIT_NAME" || true
  exit 1
fi

OK=0
for i in $(seq 1 12); do
  H_CODE="$(http_code https://pulse.mcoreai.com/health)"
  R_CODE="$(http_code https://pulse.mcoreai.com/)"
  if [[ "$H_CODE" == "200" && "$R_CODE" == "200" ]]; then
    echo "[VERIFIED] https://pulse.mcoreai.com/health=200 | / = 200 (attempt ${i})"
    OK=1
    break
  fi
  sleep 2
done

if [[ "$OK" -ne 1 ]]; then
  echo "[AUTO-ROLLBACK] Public health probe failed (health=${H_CODE:-000}, root=${R_CODE:-000}); restoring ${RESTORE_SRC}"
  run_priv cp -a "$RESTORE_SRC" "$CFG"
  run_priv cloudflared tunnel --config "$CFG" ingress validate
  run_priv systemctl restart "$UNIT_NAME"
  echo "[AUTO-ROLLBACK] Legacy :18090=$(http_code http://127.0.0.1:18090/) | Public=$(http_code https://pulse.mcoreai.com/)"
  exit 1
fi

echo "[PROTECTED] Legacy :18090/ -> HTTP $(http_code http://127.0.0.1:18090/) | MCP :18089 -> TCP $(ss -tln | grep -qE ':18089\b' && echo LISTENING || echo DOWN)"
echo "[DONE] Cutover applied & verified cleanly. Rollback: ${SCRIPT_DIR}/cutover-18090.sh --rollback ${RESTORE_SRC}"
