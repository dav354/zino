#!/bin/bash
set -euo pipefail

# Builds Zino and its access checks offline. capture.py keeps the resulting disk.
[[ $(</sys/class/dmi/id/product_serial) == zino-lab ]]
[[ -c /dev/virtio-ports/org.zino.progress && -c /dev/virtio-ports/org.zino.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zino.progress 2>&1
trap 'echo "Building Zino failed at line $LINENO"' ERR
export LC_ALL=C
mkdir -p /mnt/seed /opt/zino
mount -o ro /dev/disk/by-label/cidata /mnt/seed
tar -C /opt/zino -xf /mnt/seed/src.tar
cd /opt/zino
# Debian's rustc-web, as an operator building from source would use (ADR 0015).
cargo build --offline --locked --release --bin zino --example pam-check --example access-check
install -m 0755 target/release/zino /usr/local/bin/zino
install -m 0755 target/release/examples/pam-check /usr/local/bin/zino-pam-check
install -m 0755 target/release/examples/access-check /usr/local/bin/zino-access-check
cd /
rm -r /opt/zino
umount /mnt/seed
cloud-init clean --logs --machine-id
sync
jq -n --arg rustc "$(rustc --version)" '{built: true, rustc: $rustc}' >/dev/virtio-ports/org.zino.report
