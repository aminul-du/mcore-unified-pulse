#!/usr/bin/env bash
set -Eeuo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
CUTOVER_DIR="${REPO_DIR}/audit/cutover"
MIN_SOAK_SECS=172800 # 48 hours
TS="$(date +%Y%m%d_%H%M%S)"

if [[ "${EUID}" -eq 0 ]]; then
  run_priv() { "$@"; }
else
  run_priv() { sudo "$@"; }
fi

as_unit_user() {
  local u="$1" uid="$2"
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

inspect_legacy_18090() {
  run_priv python3 - <<'PY_LEG'
import json, pwd, re, subprocess
from pathlib import Path

def sh(cmd):
    r = subprocess.run(cmd, text=True, capture_output=True)
    return r.returncode, r.stdout.strip()

_, ss_out = sh(["ss", "-tlnp"])
pid = None
for line in ss_out.splitlines()[1:]:
    if re.search(r':18090\b', line):
        m = re.search(r'pid=(\d+)', line)
        if m:
            pid = m.group(1)
            break

if not pid:
    print(json.dumps({"running": False}))
    raise SystemExit(0)

p = Path(f"/proc/{pid}")
p_uid = p.stat().st_uid
p_user = pwd.getpwuid(p_uid).pw_name
cg = (p / "cgroup").read_text(errors="replace").strip() if (p / "cgroup").exists() else ""
cmd = (p / "cmdline").read_bytes().replace(b"\x00", b" ").decode(errors="replace").strip() if (p / "cmdline").exists() else ""
cmd = re.sub(r'(--token[= ]|--api-?key[= ]|--secret[= ])\S+', r'\1[REDACTED]', cmd, flags=re.I)
cwd = str((p / "cwd").resolve()) if (p / "cwd").exists() else "unknown"
env_keys = sorted({
    chunk.decode(errors="replace").split("=", 1)[0]
    for chunk in ((p / "environ").read_bytes().split(b"\x00") if (p / "environ").exists() else [])
    if b"=" in chunk
})

mode, unit_user, unit_uid, unit_name = "STANDALONE", p_user, p_uid, "NONE"
mu = re.search(r'user@(\d+)\.service/.*/([A-Za-z0-9_.@-]+\.service)\b', cg)
ms = re.search(r'/([A-Za-z0-9_.@-]+\.service)\b', cg)
if mu:
    unit_uid = int(mu.group(1))
    unit_user = pwd.getpwuid(unit_uid).pw_name
    unit_name = mu.group(2)
    mode = "SYSTEMD_USER"
elif ms:
    unit_name = ms.group(1)
    mode = "SYSTEMD_SYSTEM"

# Check if any protected port shares this same PID or systemd unit
shared_ports = []
for line in ss_out.splitlines()[1:]:
    mp = re.search(r':(18088|18089|18091|5176|5177|8000|8080|8100|8300)\b', line)
    if not mp:
        continue
    other_pids = re.findall(r'pid=(\d+)', line)
    for op in other_pids:
        if op == pid:
            shared_ports.append(mp.group(1))
        elif unit_name != "NONE":
            ocg = Path(f"/proc/{op}/cgroup").read_text(errors="replace") if Path(f"/proc/{op}/cgroup").exists() else ""
            if unit_name in ocg:
                shared_ports.append(mp.group(1))

_, etimes = sh(["ps", "-o", "etimes=", "-p", pid])
print(json.dumps({
    "running": True,
    "pid": pid,
    "owner": p_user,
    "owner_uid": p_uid,
    "mode": mode,
    "unit_user": unit_user,
    "unit_uid": unit_uid,
    "unit_name": unit_name,
    "cwd": cwd,
    "cmdline_redacted": cmd,
    "env_keys_only": env_keys,
    "uptime_secs": int(etimes.strip()) if etimes.strip().isdigit() else 0,
    "shared_protected_ports": sorted(set(shared_ports)),
}))
PY_LEG
}

get_active_tunnel_pulse_port() {
  run_priv python3 - <<'PY_TP'
import re, subprocess
from pathlib import Path

for pid in subprocess.run(["pgrep", "-x", "cloudflared"], text=True, capture_output=True).stdout.split():
    p = Path(f"/proc/{pid}/cmdline")
    if not p.exists():
        continue
    toks = [t.decode(errors="replace") for t in p.read_bytes().split(b"\x00") if t]
    for i, t in enumerate(toks):
        cand = toks[i + 1] if t == "--config" and i + 1 < len(toks) else (t.split("=", 1)[1] if t.startswith("--config=") else "")
        if cand and "mcore-ai-plane" in cand and Path(cand).is_file():
            in_pulse = False
            for line in Path(cand).read_text(encoding="utf-8", errors="replace").splitlines():
                if re.match(r'^\s*(?:-\s*)?hostname:\s*[\'"]?pulse\.mcoreai\.com[\'"]?\s*(?:#.*)?$', line):
                    in_pulse = True
                    continue
                if in_pulse:
                    m = re.match(r'^\s*(?:-\s*)?service:\s*[\'"]?https?://[^:/\'"]+:(\d+)', line)
                    if m:
                        print(f"{cand}:{m.group(1)}")
                        raise SystemExit(0)
                    if re.match(r'^\s*(?:-\s*)?hostname:|^\s*-\s*service:', line):
                        in_pulse = False
print("NOT_FOUND:UNKNOWN")
PY_TP
}

get_new_service_uptime_secs() {
  local mp
  mp="$(run_priv systemctl show --value -p MainPID mcore-unified-pulse.service 2>/dev/null || echo 0)"
  if [[ "$mp" =~ ^[0-9]+$ && "$mp" -gt 0 ]]; then
    ps -o etimes= -p "$mp" 2>/dev/null | tr -d ' ' || echo 0
  else
    echo 0
  fi
}

MODE="dry-run"
CONFIRM=0
FORCE_48H=0
RESTORE_DIR=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run) MODE="dry-run"; shift ;;
    --apply) MODE="apply"; shift ;;
    --confirm-retire-18090) CONFIRM=1; shift ;;
    --force-override-48h) FORCE_48H=1; shift ;;
    --restore)
      MODE="restore"
      RESTORE_DIR="${2:-}"
      [[ -n "$RESTORE_DIR" ]] && shift 2 || shift
      ;;
    -h|--help)
      echo "Usage: $0 [--dry-run] | [--apply --confirm-retire-18090 [--force-override-48h]] | [--restore <snapshot_dir>]"
      exit 0
      ;;
    *) echo "[ERROR] Unknown flag: $1"; exit 2 ;;
  esac
done

if [[ "$MODE" == "restore" ]]; then
  [[ -n "$RESTORE_DIR" && -f "${RESTORE_DIR}/legacy_meta.json" ]] || { echo "[ERROR] Provide snapshot dir containing legacy_meta.json"; exit 1; }
  IFS=$'\t' read -r LMODE LUSER LUID LUNIT < <(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("\t".join([str(d["mode"]),str(d["unit_user"]),str(d["unit_uid"]),str(d["unit_name"])]))' "${RESTORE_DIR}/legacy_meta.json")
  if [[ "$LMODE" == "SYSTEMD_USER" ]]; then
    as_unit_user "$LUSER" "$LUID" systemctl --user enable --now "$LUNIT"
  elif [[ "$LMODE" == "SYSTEMD_SYSTEM" ]]; then
    run_priv systemctl enable --now "$LUNIT"
  else
    echo "[MANUAL_RESTORE] Legacy was STANDALONE. Inspect ${RESTORE_DIR}/legacy_meta.json for original cmdline_redacted and cwd."
    exit 3
  fi
  sleep 2
  echo "[RESTORE] LOCAL_18090=$(http_code http://127.0.0.1:18090/)"
  [[ "$(http_code http://127.0.0.1:18090/)" == "200" ]] || exit 1
  echo "[RESTORE] Legacy :18090 back online."
  exit 0
fi

LEG_JSON="$(inspect_legacy_18090)"
TP_INFO="$(get_active_tunnel_pulse_port)"
TP_CFG="${TP_INFO%:*}"
TP_PORT="${TP_INFO#*:}"
NEW_STATE="$(run_priv systemctl is-active mcore-unified-pulse.service 2>/dev/null || echo inactive)"
NEW_UP_SECS="$(get_new_service_uptime_secs)"
NEW_UP_HRS="$(python3 -c "print(round(${NEW_UP_SECS}/3600.0, 2))")"
PUB_HEALTH="$(curl -sS --max-time 6 https://pulse.mcoreai.com/health 2>/dev/null || true)"
PUB_ROOT_CODE="$(http_code https://pulse.mcoreai.com/)"
ARENA_CODE="$(http_code https://arena.mcoreai.com/)"
MCP_CODE="$(http_code https://mcp.mcoreai.com/mcp)"

echo "[GATE] Active tunnel config: ${TP_CFG} -> pulse.mcoreai.com port ${TP_PORT}"
echo "[GATE] mcore-unified-pulse.service: state=${NEW_STATE} | uptime=${NEW_UP_HRS}h (target >= 48.0h)"
echo "[GATE] Public: pulse/=${PUB_ROOT_CODE} | arena/=${ARENA_CODE} | mcp/mcp=${MCP_CODE}"
echo "[GATE] Legacy :18090 metadata: ${LEG_JSON}"

LEG_RUNNING="$(echo "$LEG_JSON" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("running", False))')"
SHARED_PORTS="$(echo "$LEG_JSON" | python3 -c 'import json,sys; print(",".join(json.load(sys.stdin).get("shared_protected_ports", [])))')"
LEG_MODE="$(echo "$LEG_JSON" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("mode", "NONE"))')"
LEG_UNIT="$(echo "$LEG_JSON" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("unit_name", "NONE"))')"
LEG_USER="$(echo "$LEG_JSON" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("unit_user", "NONE"))')"
LEG_UID="$(echo "$LEG_JSON" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("unit_uid", "0"))')"

BLOCK=0
[[ "$NEW_STATE" == "active" ]] || { echo "[BLOCK] mcore-unified-pulse.service is not active"; BLOCK=1; }
[[ "$TP_PORT" == "18091" ]] || { echo "[BLOCK] Active tunnel still routes pulse.mcoreai.com to ${TP_PORT} (expected 18091)"; BLOCK=1; }
echo "$PUB_HEALTH" | grep -q '127\.0\.0\.1:18091' || { echo "[BLOCK] Public /health did not confirm bind_addr=127.0.0.1:18091"; BLOCK=1; }
[[ "$PUB_ROOT_CODE" == "200" && "$ARENA_CODE" == "200" ]] || { echo "[BLOCK] Public pulse or arena returned non-200"; BLOCK=1; }
[[ -z "$SHARED_PORTS" ]] || { echo "[BLOCK] Legacy :18090 shares unit/PID with protected ports: ${SHARED_PORTS}"; BLOCK=1; }
if [[ "$LEG_UNIT" =~ (cloudflared|mcore-cf-tunnel|mcore-unified-pulse|arena|mcp) ]]; then
  echo "[BLOCK] Refusing to stop protected unit name: ${LEG_UNIT}"
  BLOCK=1
fi
if [[ "$NEW_UP_SECS" -lt "$MIN_SOAK_SECS" && "$FORCE_48H" -ne 1 ]]; then
  echo "[HOLD_48H] Uptime is ${NEW_UP_HRS}h (under 48h warm-standby window)."
  [[ "$MODE" == "apply" ]] && BLOCK=1
fi

if [[ "$MODE" == "dry-run" ]]; then
  echo "[DRY-RUN] Ready to retire now (if 48h met)? $([[ "$BLOCK" -eq 0 && "$NEW_UP_SECS" -ge "$MIN_SOAK_SECS" ]] && echo YES || echo NOT_YET)"
  echo "[DRY-RUN] No services stopped. After 48h green soak, run:"
  echo "  ${SCRIPT_DIR}/retire-legacy-18090.sh --apply --confirm-retire-18090"
  exit 0
fi

if [[ "$CONFIRM" -ne 1 ]]; then
  echo "[REFUSED] --apply requires --confirm-retire-18090"
  exit 2
fi
if [[ "$BLOCK" -ne 0 ]]; then
  echo "[ABORT] Safety gate(s) blocked retirement — legacy :18090 kept running."
  exit 1
fi
if [[ "$LEG_RUNNING" != "True" ]]; then
  echo "[OK] Legacy :18090 is already stopped."
  exit 0
fi

SNAP_DIR="${CUTOVER_DIR}/retire_18090_${TS}"
mkdir -p "$SNAP_DIR"
echo "$LEG_JSON" > "${SNAP_DIR}/legacy_meta.json"
chmod 600 "${SNAP_DIR}/legacy_meta.json"

if [[ "$LEG_MODE" == "SYSTEMD_USER" ]]; then
  as_unit_user "$LEG_USER" "$LEG_UID" systemctl --user cat "$LEG_UNIT" --no-pager > "${SNAP_DIR}/${LEG_UNIT}.unit.bak" 2>/dev/null || true
  as_unit_user "$LEG_USER" "$LEG_UID" systemctl --user disable --now "$LEG_UNIT"
elif [[ "$LEG_MODE" == "SYSTEMD_SYSTEM" ]]; then
  run_priv systemctl cat "$LEG_UNIT" --no-pager > "${SNAP_DIR}/${LEG_UNIT}.unit.bak" 2>/dev/null || true
  run_priv systemctl disable --now "$LEG_UNIT"
else
  echo "[HOLD] Legacy :18090 is STANDALONE — snapshot saved to ${SNAP_DIR}; stop manually after confirming no cron/supervisor respawns it."
  exit 3
fi

sleep 3
P_AFTER="$(http_code https://pulse.mcoreai.com/health)"
A_AFTER="$(http_code https://arena.mcoreai.com/)"
M_AFTER="$(http_code https://mcp.mcoreai.com/mcp)"
OV_AFTER="$(http_code http://127.0.0.1:18091/api/overview)"
echo "[POST-RETIRE] pulse/health=${P_AFTER} | arena/=${A_AFTER} | mcp/mcp=${M_AFTER} | overview_18091=${OV_AFTER} | legacy_18090=$(http_code http://127.0.0.1:18090/)"
if [[ "$P_AFTER" != "200" || "$A_AFTER" != "200" || "$OV_AFTER" != "200" ]]; then
  echo "[AUTO-RESTORE] Post-retire probe degraded — re-enabling ${LEG_UNIT}!"
  "$0" --restore "$SNAP_DIR"
  exit 1
fi
echo "[DONE] Legacy :18090 retired cleanly. Snapshot/Restore: ${SCRIPT_DIR}/retire-legacy-18090.sh --restore ${SNAP_DIR}"
