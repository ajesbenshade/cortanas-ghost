# shellcheck shell=bash
# scripts/common.sh — shared configuration for host-side device helpers.
#
# Source this from any script that talks to the speaker over SSH:
#
#     SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
#     . "$SCRIPT_DIR/../common.sh"    # from scripts/device/*.sh
#     . "$SCRIPT_DIR/../common.sh"    # from scripts/kexec/*.sh
#
# After sourcing you have:
#
#     $ENCORE_DEVICE_IP   — target speaker (default 192.168.43.1, the AP)
#     $ENCORE_SSH_KEY     — optional private key for the installed administrator
#                           public key (otherwise the normal ssh agent/config is used)
#     $ENCORE_SSH_OPTS    — key-only ssh options for the legacy Dropbear server
#     $ENCORE_SSH         — prebuilt `ssh ... root@$ENCORE_DEVICE_IP`
#     $ENCORE_SCP         — prebuilt `scp ...` (caller appends paths)
#
# To override the device IP per machine, drop a .encore-env file at the
# repo root (gitignored, see .encore-env.example) or export
# ENCORE_DEVICE_IP in your shell before running a script. Most scripts
# also accept a positional IP as `$1` for one-off overrides.

# Load optional user-local overrides from the repo root.
_encore_repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [ -f "$_encore_repo_root/.encore-env" ]; then
    # shellcheck disable=SC1091
    . "$_encore_repo_root/.encore-env"
fi
unset _encore_repo_root

# Defaults. The AP IP is what every speaker serves on first boot before
# it's joined your WiFi. After it's on your LAN, override via .encore-env
# (e.g. ENCORE_DEVICE_IP=encore.local or your DHCP-assigned address).
: "${ENCORE_DEVICE_IP:=192.168.43.1}"
: "${ENCORE_SSH_KEY:=}"

ENCORE_SSH_OPTS="-o HostKeyAlgorithms=+ssh-rsa -o PubkeyAcceptedKeyTypes=+ssh-rsa -o PreferredAuthentications=publickey -o BatchMode=yes -o StrictHostKeyChecking=accept-new"
if [ -n "$ENCORE_SSH_KEY" ]; then
    if [ ! -f "$ENCORE_SSH_KEY" ]; then
        echo "ERROR: ENCORE_SSH_KEY does not exist: $ENCORE_SSH_KEY" >&2
        return 1 2>/dev/null || exit 1
    fi
    ENCORE_SSH_OPTS="$ENCORE_SSH_OPTS -o IdentitiesOnly=yes -i $ENCORE_SSH_KEY"
fi
ENCORE_SSH="ssh $ENCORE_SSH_OPTS root@$ENCORE_DEVICE_IP"
ENCORE_SCP="scp $ENCORE_SSH_OPTS"

export ENCORE_DEVICE_IP ENCORE_SSH_KEY ENCORE_SSH_OPTS ENCORE_SSH ENCORE_SCP
