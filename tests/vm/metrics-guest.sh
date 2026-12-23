#!/bin/bash
set -euo pipefail

# Never touch storage or accounts outside the disposable guest.
[[ $(</sys/class/dmi/id/product_serial) == zfsui-lab ]]
[[ -c /dev/virtio-ports/org.zfsui.progress && -c /dev/virtio-ports/org.zfsui.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zfsui.progress 2>&1
trap 'echo "Guest setup failed at line $LINENO"' ERR
[[ $(</sys/block/vdb/serial) == zfsui-pool ]]
[[ $(</sys/block/vdc/serial) == zfsui-mirror1 ]]
[[ $(</sys/block/vdd/serial) == zfsui-mirror2 ]]
export LC_ALL=C
modprobe zfs
udevadm settle
# The empty floppy drive answers late after boot. It is the removable device in this probe.
modprobe floppy
for _ in {1..60}; do
    [[ -e /sys/block/fd0 ]] && break
    sleep 1
done
[[ -e /sys/block/fd0 ]]
# The reader: no login, no home, no supplementary groups.
useradd --system --no-create-home --shell /usr/sbin/nologin watcher

sources=(/proc/spl/kstat/zfs/arcstats /proc/stat /proc/pressure/cpu /proc/pressure/memory
    /proc/pressure/io /proc/net/dev /proc/diskstats /proc/meminfo)
# One reading of every candidate source as watcher, with the monotonic clock beside it.
reading() {
    local file rc
    {
        for file in /proc/uptime "${sources[@]}"; do
            rc=0
            setpriv --reuid=watcher --regid=watcher --clear-groups env -i LC_ALL=C \
                /usr/bin/cat "$file" </dev/null >out 2>err || rc=$?
            jq -n --arg file "$file" --argjson rc "$rc" --rawfile stdout out --rawfile stderr err \
                '{($file): {exit: $rc, stdout: $stdout, stderr: $stderr}}'
        done
        # Whole block devices with their removable flag and whether hardware backs them;
        # partitions live below their disk.
        rc=0
        # shellcheck disable=SC2016 # expanded by the reader's shell
        setpriv --reuid=watcher --regid=watcher --clear-groups env -i LC_ALL=C \
            /bin/sh -c 'for d in /sys/block/*; do echo "${d##*/} $(cat "$d/removable") $([ -e "$d/device" ] && echo 1 || echo 0)"; done' \
            </dev/null >out 2>err || rc=$?
        jq -n --argjson rc "$rc" --rawfile stdout out --rawfile stderr err \
            '{"/sys/block": {exit: $rc, stdout: $stdout, stderr: $stderr}}'
        # Interfaces and whether hardware backs them.
        rc=0
        # shellcheck disable=SC2016 # expanded by the reader's shell
        setpriv --reuid=watcher --regid=watcher --clear-groups env -i LC_ALL=C \
            /bin/sh -c 'for d in /sys/class/net/*; do echo "${d##*/} $([ -e "$d/device" ] && echo 1 || echo 0)"; done' \
            </dev/null >out 2>err || rc=$?
        jq -n --argjson rc "$rc" --rawfile stdout out --rawfile stderr err \
            '{"/sys/class/net": {exit: $rc, stdout: $stdout, stderr: $stderr}}'
    } | jq -s add
}
# phase NAME EXPECTATION COMMAND...: read, run a known workload, read again.
phase() {
    local name=$1 expect=$2
    shift 2
    echo "Phase: $name"
    reading >before
    "$@"
    reading >after
    jq -n --arg name "$name" --arg expect "$expect" --slurpfile before before --slurpfile after after \
        '{name: $name, expect: $expect, before: $before[0], after: $after[0]}' >>phases
}
spin() {
    # One busy CPU out of four for about two seconds.
    taskset -c 0 timeout 2 sh -c 'while :; do :; done' || true
}
raw_write() {
    dd if=/dev/zero of=/dev/vdd bs=1M count=32 oflag=direct status=none
}
loopback() {
    socat -u TCP-LISTEN:19000,bind=127.0.0.1,reuseaddr OPEN:/dev/null &
    local listener=$!
    sleep 0.5
    head -c 16M /dev/zero | socat -u STDIN TCP:127.0.0.1:19000
    wait "$listener"
}
pool_io() {
    head -c 256M /dev/urandom >/mnt/data/fill
    zpool sync tank
    cat /mnt/data/fill >/dev/null
}

cd "$(mktemp -d)"
zpool create -m none tank mirror /dev/vdb /dev/vdc
zfs create -o mountpoint=/mnt/data tank/data
# A zvol and the system disk's partitions show stacked and partition rows.
zfs create -V 32M tank/volume
udevadm settle
# A bridge is an interface without hardware.
ip link add br0 type bridge
{
    for file in "${sources[@]}"; do
        stat -c '%n %a %U %G' "$file"
    done
} >permissions
nproc >cpus
: >phases
phase idle "no workload for two seconds" sleep 2
phase cpu "one of four CPUs busy for about two seconds" spin
phase raw-disk "exactly 32 MiB written to vdd with O_DIRECT" raw_write
phase loopback "16 MiB sent over lo" loopback
phase pool "256 MiB written to and read from tank" pool_io
jq -n --arg kernel "$(uname -r)" --arg zfs "$(zfs version | tr '\n' ' ')" --rawfile permissions permissions \
    --argjson cpus "$(<cpus)" --slurpfile phases phases \
    '{kernel: $kernel, zfs: $zfs, cpus: $cpus, permissions: ($permissions | rtrimstr("\n") | split("\n")),
      phases: $phases}' >/dev/virtio-ports/org.zfsui.report
