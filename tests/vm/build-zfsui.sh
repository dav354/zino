#!/bin/bash
set -euo pipefail

# Builds zfsui and its access checks offline. capture.py keeps the resulting disk.
[[ $(</sys/class/dmi/id/product_serial) == zfsui-lab ]]
[[ -c /dev/virtio-ports/org.zfsui.progress && -c /dev/virtio-ports/org.zfsui.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zfsui.progress 2>&1
trap 'echo "Building zfsui failed at line $LINENO"' ERR
export LC_ALL=C
mkdir -p /mnt/seed /opt/zfsui
mount -o ro /dev/disk/by-label/cidata /mnt/seed
tar -C /opt/zfsui -xf /mnt/seed/src.tar
cd /opt/zfsui
# Debian's rustc-web, as an operator building from source would use (ADR 0015).
cargo build --offline --locked --release --bin zfsui --example pam-check --example access-check
install -m 0755 target/release/zfsui /usr/local/bin/zfsui
install -m 0755 target/release/examples/pam-check /usr/local/bin/zfsui-pam-check
install -m 0755 target/release/examples/access-check /usr/local/bin/zfsui-access-check
cd /
rm -r /opt/zfsui
umount /mnt/seed
cloud-init clean --logs --machine-id
sync
jq -n --arg rustc "$(rustc --version)" '{built: true, rustc: $rustc}' >/dev/virtio-ports/org.zfsui.report
