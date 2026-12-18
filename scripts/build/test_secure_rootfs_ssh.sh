#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

ROOTFS="$TMP/rootfs"
mkdir -p "$ROOTFS/etc" "$ROOTFS/usr/sbin"
printf 'root:$6$shared:0:0:99999:7:::\n' > "$ROOTFS/etc/shadow"
printf '#!/bin/sh\nexit 0\n' > "$ROOTFS/usr/sbin/dropbear"
chmod 755 "$ROOTFS/usr/sbin/dropbear"

bash "$SCRIPT_DIR/secure_rootfs_ssh.sh" "$ROOTFS" >/dev/null
grep -q '^root:!:0:0:' "$ROOTFS/etc/shadow"
grep -q 'encore-real" -s "\$@"' "$ROOTFS/usr/sbin/dropbear"
[ ! -e "$ROOTFS/root/.ssh/authorized_keys" ]

ROOTFS_WITH_KEY="$TMP/rootfs-key"
mkdir -p "$ROOTFS_WITH_KEY/etc" "$ROOTFS_WITH_KEY/usr/sbin"
printf 'root:*:0:0:99999:7:::\n' > "$ROOTFS_WITH_KEY/etc/shadow"
printf '#!/bin/sh\nexit 0\n' > "$ROOTFS_WITH_KEY/usr/sbin/dropbear"
PUBLIC_KEY="$TMP/admin.pub"
printf 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEtest admin@device\n' > "$PUBLIC_KEY"
bash "$SCRIPT_DIR/secure_rootfs_ssh.sh" "$ROOTFS_WITH_KEY" "$PUBLIC_KEY" >/dev/null
cmp "$PUBLIC_KEY" "$ROOTFS_WITH_KEY/root/.ssh/authorized_keys"
case "$(uname -s)" in
    MINGW*|MSYS*)
        ;;
    *)
        [ "$(stat -c '%a' "$ROOTFS_WITH_KEY/root/.ssh")" = "700" ]
        [ "$(stat -c '%a' "$ROOTFS_WITH_KEY/root/.ssh/authorized_keys")" = "600" ]
        ;;
esac

echo "SSH rootfs hardening tests passed"
