#!/bin/bash
set -euo pipefail

# Never run storage setup outside the disposable guest.
[[ $(< /sys/class/dmi/id/product_serial) == zfsui-lab ]]
[[ -c /dev/virtio-ports/org.zfsui.progress && -c /dev/virtio-ports/org.zfsui.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zfsui.progress 2>&1
trap 'echo "Guest setup failed at line $LINENO"' ERR
[[ $(< /sys/block/vdb/serial) == zfsui-pool ]]
[[ $(< /sys/block/vdc/serial) == zfsui-mirror1 ]]
[[ $(< /sys/block/vdd/serial) == zfsui-mirror2 ]]
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux jq
modprobe zfs
udevadm settle

probe() {
    local rc=0
    runuser -u nobody -- env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin "$@" </dev/null >out 2>err || rc=$?
    jq -n --args --rawfile stdout out --rawfile stderr err --argjson rc "$rc" \
        '{argv: $ARGS.positional, exit: $rc, stdout: $stdout, stderr: $stderr}' -- "$@"
}

observe() {
    probe /usr/sbin/zpool list -jp -o name,guid,health,size,allocated,free
    probe /usr/sbin/zpool status -j
}

probe_inventory() {
    observe
    probe /usr/sbin/zpool get -j all
    probe /usr/sbin/zfs list -jp -t filesystem,volume -o name,guid,type,used,available,referenced,mounted,mountpoint,volsize
    probe /usr/sbin/zfs get -jp -t filesystem,volume guid,compression,quota,encryption,keystatus
}

cd "$(mktemp -d)"
{
    probe /usr/bin/id
    probe /usr/sbin/zfs version
    probe /usr/bin/stat -c '%a %U %G' /dev/zfs
} >baseline
probe_inventory >empty
zpool create -m none tank /dev/vdb
zpool sync tank
observe >healthy

zfs set compression=lz4 tank
zfs create -o mountpoint=/mnt/media -o quota=128M tank/media
zfs create -u tank/media/photos
zfs create -V 32M tank/volume
# The random key stays in guest RAM and never enters the report.
key=$(mktemp /run/zfsui-key.XXXXXXXX)
head -c 32 /dev/urandom >"$key"
zfs create -u -o encryption=on -o keyformat=raw -o keylocation="file://$key" tank/locked
rm -- "$key"
zfs unload-key tank/locked

zpool create -o compatibility=legacy -m none archive mirror /dev/vdc /dev/vdd
zpool offline -f archive /dev/vdd
zpool sync
probe_inventory >inventory

# Check that a device permission failure is distinguishable from an empty host.
chmod 0600 /dev/zfs
probe_inventory >denied
jq -n --arg kernel "$(uname -r)" --slurpfile baseline baseline --slurpfile empty empty \
    --slurpfile healthy healthy --slurpfile inventory inventory --slurpfile denied denied \
    '{kernel: $kernel, baseline: $baseline, empty: $empty, healthy: $healthy, inventory: $inventory, denied: $denied}' \
    >/dev/virtio-ports/org.zfsui.report
