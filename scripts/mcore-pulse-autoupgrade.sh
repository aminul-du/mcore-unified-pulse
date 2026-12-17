#!/usr/bin/env bash
set -Euo pipefail

REPO="/srv/mcore/mcore-unified-pulse"
TARGET_USER="mcoreai"
TARGET_GROUP="mcoreai"
TARGET_HOME="/home/mcoreai"
BIN="${REPO}/target/release/mcore-unified-pulse"
STATE_JSON="${REPO}/audit/evidence/autoupgrade-state.json"
HIST_JSON="${REPO}/audit/evidence/upgrade-history.json"
LOCK_FILE="/run/mcore-pulse-autoupgrade.lock"
SECRET_RE='[c]fat_[A-Za-z0-9_-]{20,}|[A]Iza[0-9A-Za-z_-]{30,}|[s]k-[A-Za-z0-9_-]{20,}|[B]earer [A-Za-z0-9._-]{20,}|-----BEGIN [A-Z ]*PRIVATE KEY-----|ey[J][A-Za-z0-9_=-]{20,}'

exec 9>"$LOCK_FILE"
flock -n 9 || { echo "[SKIP] Another autoupgrade run is active."; exit 0; }

if [[ "${EUID}" -eq 0 ]]; then
  run_priv() { "$@"; }
  run_user() { runuser -u "$TARGET_USER" -- env HOME="$TARGET_HOME" GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0 "$@"; }
else
  run_priv() { sudo "$@"; }
  run_user() { env HOME="$TARGET_HOME" GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0 "$@"; }
fi

http_code() {
  local c
  c="$(curl -s -o /dev/null -w '%{http_code}' --max-time 6 "$1" 2>/dev/null || true)"
  echo "${c:-000}"
}

record_state() {
  local status="$1" local_sha="$2" remote_sha="$3" detail="$4"
  python3 - "$STATE_JSON" "$HIST_JSON" "$status" "$local_sha" "$remote_sha" "$detail" <<'PY_REC'
import json, os, pwd, sys
from datetime import datetime, timezone
from pathlib import Path
sp, hp, st, lsha, rsha, det = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5], sys.argv[6]
now = datetime.now(timezone.utc).isoformat()
def aw(p, obj):
    tmp = p.with_suffix(".tmp")
    tmp.write_text(json.dumps(obj, indent=2) + "\n", encoding="utf-8")
    os.chmod(tmp, 0o644)
    try:
        pw = pwd.getpwnam("mcoreai")
        os.chown(tmp, pw.pw_uid, pw.pw_gid)
    except Exception:
        pass
    os.replace(tmp, p)
aw(sp, {"checked_utc": now, "status": st, "local_sha": lsha, "remote_sha": rsha, "detail": det})
if st in ("UPGRADED", "ROLLED_BACK", "BLOCKED_SECRET", "FAILED_BUILD"):
    hist = json.loads(hp.read_text(encoding="utf-8")) if hp.is_file() else []
    hist.insert(0, {"utc": now, "status": st, "from": lsha, "to": rsha, "detail": det})
    aw(hp, hist[:25])
PY_REC
}

LOCAL_SHA="$(run_user git -C "$REPO" rev-parse HEAD 2>/dev/null || echo UNKNOWN)"
if ! run_user timeout 30 git -C "$REPO" fetch origin main >/dev/null 2>&1; then
  record_state "FETCH_SKIPPED" "${LOCAL_SHA:0:12}" "UNKNOWN" "origin/main unreachable (offline or SSH key prompt)"
  exit 0
fi

REMOTE_SHA="$(run_user git -C "$REPO" rev-parse origin/main 2>/dev/null || echo UNKNOWN)"
if [[ "$LOCAL_SHA" == "$REMOTE_SHA" ]]; then
  /usr/bin/python3 /usr/local/bin/mcore-integrity-check.py --verify >/dev/null 2>&1 || true
  record_state "UP_TO_DATE" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "Running latest origin/main"
  exit 0
fi

# Safety: require fast-forward lineage & clean working tree
if ! run_user git -C "$REPO" merge-base --is-ancestor "$LOCAL_SHA" "$REMOTE_SHA"; then
  record_state "DIVERGED_HOLD" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "Non-fast-forward history; manual review required"
  exit 0
fi
DIRTY_CNT="$(run_user git -C "$REPO" status --porcelain | wc -l)"
if [[ "$DIRTY_CNT" -gt 0 ]]; then
  record_state "DIRTY_HOLD" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "Working tree has ${DIRTY_CNT} local edit(s); holding auto-upgrade"
  exit 0
fi
if run_user git -C "$REPO" diff "${LOCAL_SHA}..${REMOTE_SHA}" | grep -qE "$SECRET_RE"; then
  record_state "BLOCKED_SECRET" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "Secret pattern detected in incoming commit diff"
  exit 1
fi

TS="$(date +%Y%m%d_%H%M%S)"
WT="/tmp/mcore-pulse-wt-${TS}"
STAGE_PID=""
cleanup() {
  [[ -n "$STAGE_PID" ]] && kill -TERM "$STAGE_PID" 2>/dev/null || true
  run_user git -C "$REPO" worktree remove --force "$WT" >/dev/null 2>&1 || true
  rm -rf "$WT" /tmp/mcore_auto_stage.log
}
trap cleanup EXIT

echo "[AUTO-UPGRADE] Building ${REMOTE_SHA:0:12} in isolated worktree ${WT}..."
run_user git -C "$REPO" worktree add --detach "$WT" "$REMOTE_SHA" >/dev/null
if ! run_user bash -c "cd '${WT}' && export CARGO_BUILD_JOBS=2 RUSTFLAGS='-C debuginfo=0' && cargo test --locked && cargo build --release --locked"; then
  record_state "FAILED_BUILD" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "cargo test or release build failed in staging worktree"
  exit 1
fi

# Stage candidate binary on :18092
run_user bash -c "cd '${WT}' && PULSE_BIND=127.0.0.1:18092 setsid nohup '${WT}/target/release/mcore-unified-pulse' </dev/null >/tmp/mcore_auto_stage.log 2>&1 & echo \$! > /tmp/mcore_auto_stage.pid"
STAGE_PID="$(cat /tmp/mcore_auto_stage.pid)"
rm -f /tmp/mcore_auto_stage.pid

stage_ok=0
for _ in $(seq 1 20); do
  if [[ "$(http_code http://127.0.0.1:18092/health)" == "200" && "$(http_code http://127.0.0.1:18092/api/live)" == "200" ]]; then
    stage_ok=1; break
  fi
  sleep 0.5
done
if [[ "$stage_ok" -ne 1 ]]; then
  record_state "FAILED_BUILD" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "Staging :18092 failed /health or /api/live"
  exit 1
fi
kill -TERM "$STAGE_PID" 2>/dev/null || true
wait "$STAGE_PID" 2>/dev/null || true
STAGE_PID=""

# Backup previous binary, fast-forward repo, swap binary atomically, restart, verify
BAK="${REPO}/audit/backups/autoupgrade_${TS}"
mkdir -p "$BAK"
cp -a "$BIN" "${BAK}/mcore-unified-pulse.bin.bak"

run_user git -C "$REPO" merge --ff-only "$REMOTE_SHA"
run_priv install -o "$TARGET_USER" -g "$TARGET_GROUP" -m 755 "${WT}/target/release/mcore-unified-pulse" "${BIN}.new"
run_priv mv -f "${BIN}.new" "$BIN"
run_priv systemctl restart mcore-unified-pulse.service

live_ok=0
for _ in $(seq 1 15); do
  if [[ "$(http_code http://127.0.0.1:18091/health)" == "200" && "$(http_code http://127.0.0.1:18091/api/live)" == "200" ]]; then
    live_ok=1; break
  fi
  sleep 1
done

if [[ "$live_ok" -ne 1 ]]; then
  echo "[AUTO-ROLLBACK] Promoted binary unhealthy — restoring ${LOCAL_SHA:0:12}!"
  run_priv install -o "$TARGET_USER" -g "$TARGET_GROUP" -m 755 "${BAK}/mcore-unified-pulse.bin.bak" "${BIN}.new"
  run_priv mv -f "${BIN}.new" "$BIN"
  run_user git -C "$REPO" reset --hard "$LOCAL_SHA"
  run_priv systemctl restart mcore-unified-pulse.service || true
  record_state "ROLLED_BACK" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "Live :18091 failed health check; restored previous binary"
  exit 1
fi

# Refresh integrity baseline + lightweight AI/snapshot refresh (no inference quota burn)
/usr/bin/python3 /usr/local/bin/mcore-integrity-check.py --write-baseline >/dev/null
/usr/local/bin/mcore-ai-skill-verify.sh --skip-inference >/dev/null 2>&1 || true
run_priv systemctl start mcore-pulse-snapshot.service || true
record_state "UPGRADED" "${LOCAL_SHA:0:12}" "${REMOTE_SHA:0:12}" "Verified on :18092, promoted to :18091, integrity baseline refreshed"
echo "[AUTO-UPGRADE PASS] ${LOCAL_SHA:0:12} -> ${REMOTE_SHA:0:12}"
