#!/bin/bash
set -euo pipefail
. "$(dirname "$0")/../common.sh"
DEVICE_IP="${1:-$ENCORE_DEVICE_IP}"
SSH="sshpass -p $ENCORE_SSH_PASS ssh $ENCORE_SSH_OPTS -o ConnectTimeout=10 root@$DEVICE_IP"
PACKAGE="${ENCORE_UPDATE_PACKAGE:-}"
if [ -z "$PACKAGE" ]; then
    echo "ERROR: ENCORE_UPDATE_PACKAGE must point to a signed .encorepkg file" >&2
    exit 2
fi
[ -f "$PACKAGE" ] || {
    echo "ERROR: update package not found: $PACKAGE" >&2
    exit 2
}
echo "=== Uploading signed update ($(wc -c < "$PACKAGE") bytes) ==="
cat "$PACKAGE" | $SSH 'cat > /run/encore_next.encorepkg'
echo "=== Staging signed update ==="
$SSH 'rm -f /lsync/encore/encore_next.encorepkg; cp /run/encore_next.encorepkg /lsync/encore/encore_next.encorepkg && sync && ls -la /lsync/encore/encore_next.encorepkg'
echo "=== Rebooting ==="
$SSH 'reboot' || true
echo "Done. Device will boot with new binary."
