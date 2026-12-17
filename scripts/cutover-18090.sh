#!/usr/bin/env bash
set -euo pipefail
MODE="${1:---dry-run}"
CONFIRM="${2:-}"
CFG="/home/mcore-ai-arena/.cloudflared/mcore-ai-plane.yml"
BAK_DIR="/srv/mcore/mcore-unified-pulse/audit/cutover/rollback_$(date +%Y%m%d_%H%M%S)"

case "$MODE" in
  --dry-run)
    echo "[DRY-RUN] Checking :18091 shadow health and :18090 legacy health..."
    curl -fsS http://127.0.0.1:18091/health && echo
    curl -fsS -o /dev/null -w "LEGACY_18090:%{http_code}\n" http://127.0.0.1:18090/
    echo "[DRY-RUN] Cutover requires explicit: ./scripts/cutover-18090.sh --apply --confirm-cutover"
    ;;
  --apply)
    if [ "$CONFIRM" != "--confirm-cutover" ]; then
      echo "[REFUSED] Missing --confirm-cutover flag. Production PID 541 / :18090 untouched."
      exit 1
    fi
    mkdir -p "$BAK_DIR"
    sudo cp -a "$CFG" "${BAK_DIR}/mcore-ai-plane.yml.bak"
    echo "[BACKUP] Saved ${BAK_DIR}/mcore-ai-plane.yml.bak"
    sudo sed -i 's|http://127.0.0.1:18090|http://127.0.0.1:18091|g' "$CFG"
    sudo cloudflared tunnel ingress validate --config "$CFG"
    echo "[APPLIED] Config validated. Reload cloudflared manually when ready: sudo systemctl reload cloudflared"
    ;;
  --rollback)
    LATEST="$(ls -1dt /srv/mcore/mcore-unified-pulse/audit/cutover/rollback_* 2>/dev/null | head -n1 || true)"
    [ -n "$LATEST" ] || { echo "[ERROR] No rollback backup found"; exit 1; }
    sudo cp -a "${LATEST}/mcore-ai-plane.yml.bak" "$CFG"
    sudo cloudflared tunnel ingress validate --config "$CFG"
    echo "[ROLLBACK] Restored ${CFG} from ${LATEST}. Reload: sudo systemctl reload cloudflared"
    ;;
  *)
    echo "Usage: $0 [--dry-run | --apply --confirm-cutover | --rollback]"
    exit 1
    ;;
esac
