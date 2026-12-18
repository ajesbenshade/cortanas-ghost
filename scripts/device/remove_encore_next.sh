#!/bin/bash
# remove_encore_next.sh — Remove staged encore_next from device if present
#
# encore_next.encorepkg is the OTA staging slot. Removing it discards the
# pending signed update before boot-time verification and promotion.
#
# Usage (from WSL):
#   bash scripts/device/remove_encore_next.sh [ip]

. "$(dirname "$0")/../common.sh"
IP="${1:-$ENCORE_DEVICE_IP}"
SSH_OPTS="$ENCORE_SSH_OPTS -o ConnectTimeout=5"

echo "=== Remove pending Encore update ==="
echo "Target: $IP"
echo ""

CMD='
if [ -f /lsync/encore/encore_next.encorepkg ]; then
    SIZE=$(wc -c < /lsync/encore/encore_next.encorepkg)
    rm -f /lsync/encore/encore_next.encorepkg
    echo "REMOVED:${SIZE}"
else
    echo "NOT_FOUND"
fi
'

RESULT=$(sshpass -p $ENCORE_SSH_PASS ssh $SSH_OPTS root@"$IP" "$CMD" 2>&1)
RC=$?

if [ $RC -ne 0 ]; then
    echo "ERROR: SSH failed (rc=$RC)"
    echo "$RESULT"
    exit 1
fi

case "$RESULT" in
    NOT_FOUND)
        echo "pending update not present — nothing to do."
        ;;
    REMOVED:*)
        SIZE="${RESULT#REMOVED:}"
        echo "Removed pending update (${SIZE} bytes)."
        echo "Supervisor will now use /lsync/encore/encore or /usr/bin/encore on next run."
        ;;
    *)
        echo "Unexpected response: $RESULT"
        exit 1
        ;;
esac
