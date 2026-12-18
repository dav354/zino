#!/bin/bash
set -euo pipefail

# Never run storage setup outside the disposable guest.
[[ $(< /sys/class/dmi/id/product_serial) == zfsui-lab ]]
[[ -c /dev/virtio-ports/org.zfsui.progress && -c /dev/virtio-ports/org.zfsui.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zfsui.progress 2>&1
trap 'echo "Guest setup failed at line $LINENO"' ERR
[[ $(< /sys/block/vdb/serial) == zfsui-pool ]]
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux jq
modprobe zfs
udevadm settle

probe() {
    local rc=0
    runuser -u nobody -- "$@" >out 2>err || rc=$?
    jq -n --args --rawfile stdout out --rawfile stderr err --argjson rc "$rc" \
        '{argv: $ARGS.positional, exit: $rc, stdout: $stdout, stderr: $stderr}' -- "$@"
}

observe() {
    probe /usr/sbin/zpool list -jp -o name,guid,health,size,allocated,free
    probe /usr/sbin/zpool status -j
}

cd "$(mktemp -d)"
{
    probe /usr/bin/id
    probe /usr/sbin/zfs version
    probe /usr/bin/stat -c '%a %U %G' /dev/zfs
} >baseline
observe >empty
zpool create -m none tank /dev/vdb
zpool sync tank
observe >healthy
jq -n --arg kernel "$(uname -r)" --slurpfile baseline baseline --slurpfile empty empty --slurpfile healthy healthy \
    '{kernel: $kernel, baseline: $baseline, empty: $empty, healthy: $healthy}' >/dev/virtio-ports/org.zfsui.report
