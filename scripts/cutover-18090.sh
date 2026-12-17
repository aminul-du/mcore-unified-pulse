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

as_unit_user() {
  local u="$1"
  local uid="$2"
  shift 2
  local uhome xdg bus
  uhome="$(getent passwd "$u" | cut -d: -f6)"
  xdg="/run/user/${uid}"
  bus="unix:path=${xdg}/bus"
  if [[ "$(id -un)" == "$u" ]]; then
    env HOME="$uhome" XDG_RUNTIME_DIR="$xdg" DBUS_SESSION_BUS_ADDRESS="$bus" "$@"
  elif [[ "${EUID}" -eq 0 ]]; then
    runuser -u "$u" -- env HOME="$uhome" XDG_RUNTIME_DIR="$xdg" DBUS_SESSION_BUS_ADDRESS="$bus" "$@"
  else
    sudo -u "$u" env HOME="$uhome" XDG_RUNTIME_DIR="$xdg" DBUS_SESSION_BUS_ADDRESS="$bus" "$@"
  fi
}

http_code() {
  local code
  code="$(curl -s -o /dev/null -w '%{http_code}' --max-time 6 "$1" 2>/dev/null || true)"
  echo "${code:-000}"
}

detect_cfg() {
  local cfg="" pid token prev=""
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

  cfg="$(run_priv find /home/mcoreai/.cloudflared /etc/cloudflared /root/.cloudflared /srv/mcore /opt/mcore -maxdepth 4 -type f -name 'mcore-ai-plane*.y*ml' 2>/dev/null | head -n 1 || true)"
  [[ -n "$cfg" && -f "$cfg" ]] && { echo "$cfg"; return 0; }
  return 1
}

detect_owner_info() {
  local cfg="$1"
  run_priv python3 - "$cfg" <<'PY_OWNER'
import pwd, re, subprocess, sys
from pathlib import Path

cfg_base = Path(sys.argv[1]).name
pids = subprocess.run(["pgrep", "-x", "cloudflared"], text=True, capture_output=True).stdout.split()

def check_user_unit(user, uid, unit):
    xdg = f"/run/user/{uid}"
    if not Path(f"{xdg}/bus").exists():
        return False
    env_args = ["env", f"XDG_RUNTIME_DIR={xdg}", f"DBUS_SESSION_BUS_ADDRESS=unix:path={xdg}/bus"]
    cmd = ["runuser", "-u", user, "--", *env_args, "systemctl", "--user", "show", "-p", "LoadState", "--value", unit]
    r = subprocess.run(cmd, text=True, capture_output=True)
    return r.returncode == 0 and r.stdout.strip() == "loaded"

def check_system_unit(unit):
    r = subprocess.run(["systemctl", "show", "-p", "LoadState", "--value", unit], text=True, capture_output=True)
    return r.returncode == 0 and r.stdout.strip() == "loaded"

for pid in pids:
    p = Path(f"/proc/{pid}")
    if not p.is_dir():
        continue
    cmdline = (p / "cmdline").read_bytes().replace(b"\x00", b" ").decode(errors="replace")
    if cfg_base not in cmdline:
        continue
    cgroup = (p / "cgroup").read_text(errors="replace")

    # 1. Check systemd --user unit inside user@<UID>.service
    mu = re.search(r'user@(\d+)\.service/.*/([A-Za-z0-9_.@-]+\.service)\b', cgroup)
    if mu:
        uid = mu.group(1)
        unit = mu.group(2)
        user = pwd.getpwuid(int(uid)).pw_name
        if check_user_unit(user, uid, unit):
            print(f"SYSTEMD_USER:{user}:{uid}:{unit}:{pid}")
            raise SystemExit(0)
        # Fallback: verify if the unit exists at system level
        if check_system_unit(unit):
            print(f"SYSTEMD_SYSTEM:root:0:{unit}:{pid}")
            raise SystemExit(0)
        print(f"UNIT_NOT_LOADED:{user}:{uid}:{unit}:{pid}")
        raise SystemExit(0)

    # 2. Check systemd system unit
    ms = re.search(r'/([A-Za-z0-9_.@-]+\.service)\b', cgroup)
    if ms:
        unit = ms.group(1)
        if check_system_unit(unit):
            print(f"SYSTEMD_SYSTEM:root:0:{unit}:{pid}")
            raise SystemExit(0)
        # Also test process owner's --user manager
        p_uid = str(p.stat().st_uid)
        p_user = pwd.getpwuid(int(p_uid)).pw_name
        if int(p_uid) >= 1000 and check_user_unit(p_user, p_uid, unit):
            print(f"SYSTEMD_USER:{p_user}:{p_uid}:{unit}:{pid}")
            raise SystemExit(0)
        print(f"UNIT_NOT_LOADED:{p_user}:{p_uid}:{unit}:{pid}")
        raise SystemExit(0)

    # 3. Standalone process (not managed by a systemd service unit)
    p_uid = str(p.stat().st_uid)
    p_user = pwd.getpwuid(int(p_uid)).pw_name
    print(f"STANDALONE:{p_user}:{p_uid}:NONE:{pid}")
    raise SystemExit(0)

# Fallback when process is currently stopped: search unit files on disk
for cand in sorted(Path("/home/mcoreai/.config/systemd/user").glob("*.service")):
    if cfg_base in cand.read_text(errors="replace"):
        uid = str(pwd.getpwnam("mcoreai").pw_uid)
        if check_user_unit("mcoreai", uid, cand.name):
            print(f"SYSTEMD_USER:mcoreai:{uid}:{cand.name}:NONE")
            raise SystemExit(0)
for cand in sorted(Path("/etc/systemd/system").glob("*.service")):
    if cfg_base in cand.read_text(errors="replace"):
        if check_system_unit(cand.name):
            print(f"SYSTEMD_SYSTEM:root:0:{cand.name}:NONE")
            raise SystemExit(0)

print("UNKNOWN:NONE:0:NONE:NONE")
PY_OWNER
}

restart_tunnel() {
  case "$OWNER_MODE" in
    SYSTEMD_USER)
      as_unit_user "$OWNER_USER" "$OWNER_UID" systemctl --user restart "$UNIT_NAME"
      ;;
    SYSTEMD_SYSTEM)
      run_priv systemctl restart "$UNIT_NAME"
      ;;
    *)
      echo "[ERROR] Cannot restart tunnel automatically for OWNER_MODE=${OWNER_MODE}"
      return 1
      ;;
  esac
}

print_restart_cmd() {
  case "$OWNER_MODE" in
    SYSTEMD_USER)
      echo "  XDG_RUNTIME_DIR=/run/user/${OWNER_UID} DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/${OWNER_UID}/bus systemctl --user restart ${UNIT_NAME}   (as ${OWNER_USER})"
      ;;
    SYSTEMD_SYSTEM)
      echo "  sudo systemctl restart ${UNIT_NAME}"
      ;;
    *)
      echo "  [HOLD] OWNER_MODE=${OWNER_MODE} (unit=${UNIT_NAME}, pid=${TUNNEL_PID}) — refusing blind restart."
      ;;
  esac
}

get_pulse_port() {
  run_priv python3 - "$1" <<'PY_GETPORT'
import re, sys
from pathlib import Path
in_pulse = False
for line in Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace").splitlines():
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
  local cfg="$1" new_port="$2" orig_ug orig_mode
  orig_ug="$(run_priv stat -c '%u:%g' "$cfg")"
  orig_mode="$(run_priv stat -c '%a' "$cfg")"
  run_priv python3 - "$cfg" "$new_port" <<'PY_REWRITE'
import re, sys
from pathlib import Path
cfg = Path(sys.argv[1])
target_port = sys.argv[2]
lines = cfg.read_text(encoding="utf-8").splitlines(keepends=True)
out, in_pulse, matched, changed = [], False, 0, 0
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
    raise SystemExit(f"Expected 1 pulse.mcoreai.com local rule, found {matched}")
if changed:
    cfg.write_text("".join(out), encoding="utf-8")
print(f"MATCHED={matched} CHANGED={changed}")
PY_REWRITE
  run_priv chown "$orig_ug" "$cfg"
  run_priv chmod "$orig_mode" "$cfg"
}

restore_cfg() {
  local src="$1" dst="$2" orig_ug orig_mode
  orig_ug="$(run_priv stat -c '%u:%g' "$dst")"
  orig_mode="$(run_priv stat -c '%a' "$dst")"
  run_priv cp -a "$src" "$dst"
  run_priv chown "$orig_ug" "$dst"
  run_priv chmod "$orig_mode" "$dst"
}

find_legacy_backup() {
  local explicit="${1:-}" bak
  if [[ -n "$explicit" && -f "$explicit" ]]; then
    echo "$explicit"
    return 0
  fi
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
    *) echo "[ERROR] Unknown flag: $1"; exit 2 ;;
  esac
done

CFG="$(detect_cfg)" || { echo "[ERROR] Could not locate mcore-ai-plane.yml"; exit 1; }
OWNER_INFO="$(detect_owner_info "$CFG")"
IFS=: read -r OWNER_MODE OWNER_USER OWNER_UID UNIT_NAME TUNNEL_PID <<< "$OWNER_INFO"
CUR_PORT="$(get_pulse_port "$CFG")"
LEGACY_BAK="$(find_legacy_backup "$ROLLBACK_FILE" || true)"

echo "[INFO] REPO_DIR=${REPO_DIR}"
echo "[INFO] CONFIG=${CFG} (pulse.mcoreai.com -> port ${CUR_PORT})"
echo "[INFO] OWNER_MODE=${OWNER_MODE} | USER=${OWNER_USER}(uid=${OWNER_UID}) | UNIT=${UNIT_NAME} | PID=${TUNNEL_PID}"
echo "[INFO] LEGACY_18090_BAK=${LEGACY_BAK:-NONE}"

if [[ "$MODE" == "dry-run" ]]; then
  echo "[DRY-RUN] Shadow :18091/health -> HTTP $(http_code http://127.0.0.1:18091/health)"
  echo "[DRY-RUN] Legacy :18090/       -> HTTP $(http_code http://127.0.0.1:18090/)"
  echo "[DRY-RUN] MCP    :18089/mcp    -> HTTP $(http_code http://127.0.0.1:18089/mcp) (405/406/200 expected)"
  echo "[DRY-RUN] Validating config..."
  run_priv cloudflared tunnel --config "$CFG" ingress validate
  echo "[DRY-RUN] Restart action that --apply will execute:"
  print_restart_cmd
  echo "[DRY-RUN] To apply cutover: ${SCRIPT_DIR}/cutover-18090.sh --apply --confirm-cutover"
  exit 0
fi

if [[ "$MODE" == "rollback" ]]; then
  [[ -n "$LEGACY_BAK" && -f "$LEGACY_BAK" ]] || { echo "[ERROR] No :18090 backup found under ${CUTOVER_DIR}"; exit 1; }
  echo "[ROLLBACK] Restoring ${LEGACY_BAK} -> ${CFG}"
  restore_cfg "$LEGACY_BAK" "$CFG"
  run_priv cloudflared tunnel --config "$CFG" ingress validate
  restart_tunnel
  sleep 3
  L18090="$(http_code http://127.0.0.1:18090/)"
  PPULSE="$(http_code https://pulse.mcoreai.com/)"
  echo "[ROLLBACK] LOCAL_18090=${L18090} | PUBLIC_PULSE=${PPULSE}"
  [[ "$L18090" == "200" && "$PPULSE" == "200" ]] || exit 1
  echo "[ROLLBACK] Completed cleanly."
  exit 0
fi

if [[ "$CONFIRM" -ne 1 ]]; then
  echo "[REFUSED] --apply requires explicit --confirm-cutover"
  exit 2
fi

if [[ "$OWNER_MODE" != "SYSTEMD_USER" && "$OWNER_MODE" != "SYSTEMD_SYSTEM" ]]; then
  echo "[HOLD] OWNER_MODE=${OWNER_MODE} (unit=${UNIT_NAME}, pid=${TUNNEL_PID}). Refusing blind restart."
  exit 3
fi

S18091="$(http_code http://127.0.0.1:18091/health)"
S18090="$(http_code http://127.0.0.1:18090/)"
[[ "$S18091" == "200" ]] || { echo "[ABORT] Shadow :18091/health -> HTTP ${S18091}"; exit 1; }
[[ "$S18090" == "200" ]] || { echo "[ABORT] Legacy :18090/ -> HTTP ${S18090}"; exit 1; }

BAK_DIR="${CUTOVER_DIR}/rollback_${TS}"
mkdir -p "$BAK_DIR"
BAK_FILE="${BAK_DIR}/$(basename "$CFG").bak"
run_priv cp -a "$CFG" "$BAK_FILE"
run_priv chown "${TARGET_USER}:${TARGET_GROUP}" "$BAK_FILE" 2>/dev/null || true
echo "[BACKUP] Saved ${BAK_FILE} (port=${CUR_PORT})"

RESTORE_SRC="$BAK_FILE"
if [[ "$CUR_PORT" != "18090" && -n "$LEGACY_BAK" && -f "$LEGACY_BAK" ]]; then
  RESTORE_SRC="$LEGACY_BAK"
fi

echo "[PATCH] Updating only pulse.mcoreai.com -> port 18091..."
if ! rewrite_pulse_port "$CFG" "18091"; then
  echo "[ABORT] Rewrite failed; restoring ${BAK_FILE}"
  restore_cfg "$BAK_FILE" "$CFG"
  exit 1
fi

echo "[VALIDATE] cloudflared tunnel --config ${CFG} ingress validate"
if ! run_priv cloudflared tunnel --config "$CFG" ingress validate; then
  echo "[ABORT] Validation failed; restoring ${BAK_FILE}"
  restore_cfg "$BAK_FILE" "$CFG"
  exit 1
fi

echo "[RESTART] Restarting ${OWNER_MODE} unit ${UNIT_NAME} (user=${OWNER_USER})..."
if ! restart_tunnel; then
  echo "[AUTO-ROLLBACK] Restart failed; restoring ${RESTORE_SRC}"
  restore_cfg "$RESTORE_SRC" "$CFG"
  exit 1
fi

OK=0
H_BODY=""
H_CODE="000"
R_CODE="000"
for i in $(seq 1 15); do
  H_BODY="$(curl -sS --max-time 6 https://pulse.mcoreai.com/health 2>/dev/null || true)"
  H_CODE="$(http_code https://pulse.mcoreai.com/health)"
  R_CODE="$(http_code https://pulse.mcoreai.com/)"
  if [[ "$H_CODE" == "200" && "$R_CODE" == "200" ]] && echo "$H_BODY" | grep -q '127\.0\.0\.1:18091'; then
    echo "[VERIFIED] https://pulse.mcoreai.com/health=200 (bind_addr=127.0.0.1:18091) | /=200 (attempt ${i})"
    OK=1
    break
  fi
  sleep 2
done

if [[ "$OK" -ne 1 ]]; then
  echo "[AUTO-ROLLBACK] Public check failed (health=${H_CODE}, root=${R_CODE}, body=${H_BODY:0:120}); restoring ${RESTORE_SRC}"
  restore_cfg "$RESTORE_SRC" "$CFG"
  run_priv cloudflared tunnel --config "$CFG" ingress validate
  restart_tunnel || true
  sleep 3
  echo "[AUTO-ROLLBACK] Legacy :18090=$(http_code http://127.0.0.1:18090/) | Public=$(http_code https://pulse.mcoreai.com/)"
  exit 1
fi

ARENA_CODE="$(http_code https://arena.mcoreai.com/)"
MCP_CODE="$(http_code https://mcp.mcoreai.com/mcp)"
echo "[SIBLINGS] arena.mcoreai.com=${ARENA_CODE} | mcp.mcoreai.com/mcp=${MCP_CODE} | legacy_18090=$(http_code http://127.0.0.1:18090/) | local_mcp_18089=$(http_code http://127.0.0.1:18089/mcp)"
echo "[DONE] Cutover verified live. Rollback: ${SCRIPT_DIR}/cutover-18090.sh --rollback ${RESTORE_SRC}"
