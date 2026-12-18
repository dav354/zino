#!/bin/bash
set -euo pipefail

# Never touch storage or accounts outside the disposable guest.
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
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux zfs-zed jq
modprobe zfs
# Small TRIM extents let the rate limit apply; 128 MiB extents finished within a second.
echo 1048576 >/sys/module/zfs/parameters/zfs_trim_extent_bytes_max
# ZED skips its start condition while the module is missing during installation.
systemctl restart zfs-zed.service
udevadm settle
# The reader: no login, no home, no groups unless a probe adds systemd-journal.
useradd --system --no-create-home --shell /usr/sbin/nologin watcher

# probe AS ARGV...: watcher (no supplementary groups), journal (watcher plus
# systemd-journal) or root (harness reference only, never a reader result).
probe() {
    local as=$1 rc=0 prefix=()
    shift
    case $as in
        watcher) prefix=(setpriv --reuid=watcher --regid=watcher --clear-groups) ;;
        journal) prefix=(setpriv --reuid=watcher --regid=watcher --groups=systemd-journal) ;;
        root) ;;
        *) return 1 ;;
    esac
    "${prefix[@]}" env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin "$@" </dev/null >out 2>err || rc=$?
    jq -n --arg as "$as" --args --rawfile stdout out --rawfile stderr err --argjson rc "$rc" \
        '{as: $as, argv: $ARGS.positional, exit: $rc, stdout: $stdout, stderr: $stderr}' -- "$@"
}

units='Id,ActiveState,SubState,Result,InvocationID,ExecMainStartTimestamp,ExecMainExitTimestamp,ExecMainCode,ExecMainStatus'
# stage NAME [UNIT]: the reader's view after a harness step.
stage() {
    echo "Stage: $1"
    {
        probe watcher /usr/sbin/zpool status -jpt
        [[ -z ${2:-} ]] || probe watcher /usr/bin/systemctl show --no-pager "--property=$units" "$2"
    } | jq -s --arg stage "$1" '{stage: $stage, at: (now | floor), probes: .}' >>stages
}
settle_unit() {
    for _ in {1..300}; do
        systemctl is-active --quiet "$1" || return 0
        sleep 1
    done
    return 1
}

cd "$(mktemp -d)"
{
    probe watcher /usr/bin/id
    probe watcher /usr/sbin/zfs version
    probe watcher /usr/bin/stat -c '%a %U %G' /dev/zfs
    probe watcher /usr/bin/cat /sys/module/zfs/parameters/zfs_trim_extent_bytes_max
    probe watcher /usr/bin/dpkg-query -W zfsutils-linux zfs-zed systemd dbus
    probe watcher /usr/bin/systemctl is-active zfs-zed.service dbus.service
    probe watcher /usr/bin/stat -c '%n %a %U %G' /var/log/journal /run/log/journal
} >baseline

# Native schedules as shipped, before and after the operator enables them for tank.
{
    probe watcher /usr/bin/systemctl list-unit-files --no-pager 'zfs-scrub*' 'zfs-trim*'
    probe watcher /usr/bin/systemctl cat --no-pager zfs-scrub-monthly@.timer zfs-scrub@.service
    probe watcher /usr/bin/systemctl cat --no-pager zfs-trim-weekly@.timer zfs-trim@.service
    probe watcher /usr/bin/cat /etc/cron.d/zfsutils-linux
    probe watcher /usr/bin/cat /usr/lib/zfs-linux/scrub
    probe watcher /usr/bin/cat /usr/lib/zfs-linux/trim
} >schedules
timers=false
if systemctl cat zfs-scrub-monthly@.timer zfs-scrub@.service zfs-trim-weekly@.timer zfs-trim@.service >/dev/null 2>&1; then
    timers=true
fi

# Enough data that throttled reads keep each operation running for a while.
zpool create -m none tank mirror /dev/vdb /dev/vdc
zfs create -o mountpoint=/mnt/data tank/data
head -c 512M /dev/urandom >/mnt/data/fill
zpool sync tank
if $timers; then
    systemctl enable --now zfs-scrub-monthly@tank.timer zfs-trim-weekly@tank.timer
    {
        probe watcher /usr/bin/systemctl show --no-pager \
            --property=Id,Unit,TimersCalendar,NextElapseUSecRealtime,LastTriggerUSec,Persistent,RandomizedDelayUSec,ActiveState \
            zfs-scrub-monthly@tank.timer zfs-trim-weekly@tank.timer
        probe watcher /usr/bin/systemctl list-timers --all --no-pager --output=json
    } >>schedules
fi
: >stages
stage idle

# Started over SSH: run, pause, cancel.
zpool scrub tank
sleep 2
stage scrub-running
zpool scrub -p tank
stage scrub-paused
zpool scrub -s tank
stage scrub-cancelled

# Started as the monthly timer would, then stopped and started again.
if $timers; then
    systemctl start --no-block zfs-scrub@tank.service
    sleep 3
    stage timer-scrub-running zfs-scrub@tank.service
    systemctl stop zfs-scrub@tank.service
    stage timer-scrub-stopped zfs-scrub@tank.service
    systemctl start --no-block zfs-scrub@tank.service
    sleep 1
    zpool wait -t scrub tank
    settle_unit zfs-scrub@tank.service
    stage timer-scrub-finished zfs-scrub@tank.service
else
    zpool scrub -w tank
    stage scrub-finished
fi

# A rate-limited TRIM over SSH, suspended, then finished by the weekly unit.
zpool trim -r 16M tank
stage trim-running
# A TRIM that already ended leaves the stage out, so the runner check fails visibly.
if zpool trim -s tank; then
    stage trim-suspended
fi
if $timers; then
    systemctl start --no-block zfs-trim@tank.service
    sleep 1
    zpool wait -t trim tank
    settle_unit zfs-trim@tank.service
    stage trim-finished zfs-trim@tank.service
else
    zpool trim -w tank
    stage trim-finished
fi

# Replacing a mirror member resilvers from the throttled survivor.
zpool replace tank /dev/vdc /dev/vdd
sleep 2
stage resilver-running
zpool wait -t resilver,replace tank
stage resilver-finished

# Give ZED time to log the last events.
sleep 5
{
    probe watcher /usr/sbin/zpool history -il tank
} >history.json
{
    probe watcher /usr/sbin/zpool events -v
    probe watcher /usr/sbin/zpool events -j
} >events.json
probe root /usr/sbin/zpool events -v >reference
fields=MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,UNIT,_SYSTEMD_UNIT,INVOCATION_ID,_SYSTEMD_INVOCATION_ID,JOB_TYPE,JOB_RESULT,MESSAGE_ID,_PID,_UID
{
    for as in watcher journal; do
        probe "$as" /usr/bin/journalctl --no-pager -b -o json "--output-fields=$fields" -t zed
        probe "$as" /usr/bin/journalctl --no-pager -b -o json "--output-fields=$fields" \
            -u zfs-scrub@tank.service -u zfs-trim@tank.service
    done
} >journal.json
jq -n --arg kernel "$(uname -r)" --argjson timers "$timers" --slurpfile baseline baseline \
    --slurpfile schedules schedules --slurpfile stages stages --slurpfile history history.json \
    --slurpfile events events.json --slurpfile journal journal.json --slurpfile reference reference \
    '{kernel: $kernel, timers_present: $timers, baseline: $baseline, schedules: $schedules,
      stages: $stages, history: $history, events: $events, journal: $journal, root_reference: $reference}' \
    >/dev/virtio-ports/org.zfsui.report
