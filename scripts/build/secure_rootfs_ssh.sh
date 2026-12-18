#!/bin/bash
set -euo pipefail

HYBRID="${1:?usage: secure_rootfs_ssh.sh ROOTFS [PUBLIC_KEY_FILE]}"
SSH_KEY_FILE="${2:-}"

SHADOW="$HYBRID/etc/shadow"
if [ ! -f "$SHADOW" ]; then
    echo "ERROR: stock rootfs has no /etc/shadow" >&2
    exit 1
fi
if ! grep -q '^root:' "$SHADOW"; then
    echo "ERROR: stock rootfs shadow file has no root account" >&2
    exit 1
fi

sed -i 's|^\(root:\)[^:]*:|\1!:|' "$SHADOW"
if ! grep -q '^root:!:' "$SHADOW"; then
    echo "ERROR: failed to lock root account" >&2
    exit 1
fi
echo '  Root account password locked'

rm -rf "$HYBRID/root/.ssh"
if [ -n "$SSH_KEY_FILE" ]; then
    if [ ! -f "$SSH_KEY_FILE" ]; then
        echo "ERROR: SSH public key file not found: $SSH_KEY_FILE" >&2
        exit 1
    fi
    if ! grep -Eq '^(ssh-(rsa|ed25519)|ecdsa-sha2-[A-Za-z0-9@._-]+) [A-Za-z0-9+/]+={0,3}( |$)' "$SSH_KEY_FILE"; then
        echo "ERROR: SSH key file must contain an OpenSSH public key" >&2
        exit 1
    fi
    mkdir -p "$HYBRID/root/.ssh"
    chmod 700 "$HYBRID/root/.ssh"
    cp "$SSH_KEY_FILE" "$HYBRID/root/.ssh/authorized_keys"
    chmod 600 "$HYBRID/root/.ssh/authorized_keys"
    echo "  Installed administrator SSH key from $SSH_KEY_FILE"
else
    echo '  No SSH key supplied; remote shell access is disabled'
fi

# Stock firmware starts this binary directly. Wrapping it means every boot
# path, including the existing init script and manual recovery, rejects
# password authentication without depending on stock init-script variables.
DROPBEAR_FOUND=0
for DROPBEAR in "$HYBRID/usr/sbin/dropbear" "$HYBRID/sbin/dropbear" "$HYBRID/usr/bin/dropbear"; do
    [ -e "$DROPBEAR" ] || continue
    DROPBEAR_FOUND=1
    REAL_DROPBEAR="${DROPBEAR}.encore-real"
    if [ -e "$REAL_DROPBEAR" ]; then
        echo "ERROR: unexpected existing Dropbear wrapper target: $REAL_DROPBEAR" >&2
        exit 1
    fi
    mv "$DROPBEAR" "$REAL_DROPBEAR"
    cat > "$DROPBEAR" <<EOF
#!/bin/sh
exec "${DROPBEAR#"$HYBRID"}.encore-real" -s "\$@"
EOF
    chmod 755 "$DROPBEAR"
done

if [ "$DROPBEAR_FOUND" -eq 1 ]; then
    echo '  Dropbear password authentication disabled'
else
    echo '  No Dropbear binary found in stock rootfs; SSH remains unavailable'
fi
