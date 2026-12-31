#!/bin/bash
# Native schedules in a disposable guest, not the Zino helper.
# Answers the open questions of openspec/changes/schedule-maintenance/design.md; capture.py does not run it.
# Usage: schedules-probe.sh RESULTS SECTION..., where each section writes RESULTS/SECTION.json.
#   packages before-reboot, restart, after-reboot sanoid names others timers cron selftest
# In this order: a restart takes back the clock that the later sections move.
# It moves the clock and needs the network once, in `packages`. Return to the snapshot of the guest afterwards.
set -euo pipefail

die() {
    echo "schedules-probe: $*" >&2
    exit 2
}

[[ $EUID == 0 && $# -ge 2 ]] || die 'run as root: schedules-probe.sh RESULTS SECTION...'
[[ $(</sys/class/dmi/id/sys_vendor) == QEMU ]] || die 'not a QEMU guest'
[[ -e /root/zino-disposable ]] || die 'touch /root/zino-disposable in a guest with a snapshot first'
# Only these three disks are erased, and only with exactly these serials.
declare -a disk
for n in 1 2 3; do
    disk[n]=/dev/disk/by-id/scsi-0QEMU_QEMU_HARDDISK_drive-scsi$n
    found=$(udevadm info -q property --property=ID_SCSI_SERIAL --value "${disk[n]}") || die "slot $n is missing"
    [[ $found == "zino-0$n" ]] || die "slot $n has serial $found"
done
export LC_ALL=C
results=$(realpath -m "$1")
shift
mkdir -p "$results"
modprobe zfs
cd "$(mktemp -d)"
reader='setpriv --reuid=nobody --regid=nogroup --clear-groups'
config=/etc/sanoid/zino
unit=/etc/systemd/system

probe() {
    local name=$1 rc=0
    echo "Probe: $name"
    timeout 300 bash -c "$2" </dev/null >out 2>err || rc=$?
    jq -nc --arg name "$name" --arg command "$2" --argjson rc "$rc" --arg at "$(date -u +%FT%TZ)" \
        --rawfile out out --rawfile err err \
        '{name: $name, command: $command, at: $at, exit: $rc, stdout: $out, stderr: $err}' >>probes
}

pools() {
    local pool
    for pool in $(zpool list -Ho name | tr ' ' '?'); do
        [[ $pool == probe* ]] || [[ $pool == rpool ]] || die "unexpected pool $pool"
    done
    zpool list probe &>/dev/null || {
        zpool create -f probe mirror "${disk[1]}" "${disk[2]}"
        zfs create probe/media
        zfs create probe/media/photos
        zfs create 'probe/with space'
    }
    zpool list 'probe b' &>/dev/null || zpool create -f 'probe b' "${disk[3]}"
}
# The clock only moves forward, so that no timer sees a date twice.
hold_clock() {
    timedatectl set-ntp false || true
    systemctl stop chrony systemd-timesyncd 2>/dev/null || true
}

# policy DATASET RECURSIVE HOURLY DAILY: one section, with every count spelled out.
policy() {
    printf '[%s]\nrecursive = %s\nautosnap = yes\nautoprune = yes\nfrequently = 0\nhourly = %s\ndaily = %s\nweekly = 0\nmonthly = 0\nyearly = 0\n' "$@"
}
snapshots="zfs list -Hp -t snapshot -o name,creation,userrefs,clones -s creation -r probe"
run_ours="systemctl start zino-snapshots.service; systemctl show zino-snapshots.service -p Result,ExecMainStatus,ConditionResult
    journalctl -u zino-snapshots.service -I -o cat --no-pager | tail -40; $snapshots"

packages() {
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends sanoid smartmontools cron jq >/dev/null
    probe versions 'cat /etc/os-release; dpkg-query -W sanoid zfsutils-linux smartmontools systemd cron; zfs version -j'
    probe units "systemctl list-unit-files --no-pager 'zfs-scrub*' 'zfs-trim*' 'sanoid*' 'smart*' 'cron*'
        systemctl cat --no-pager sanoid.service sanoid.timer sanoid-prune.service zfs-scrub@.service zfs-scrub-{weekly,monthly}@.timer zfs-trim@.service zfs-trim-{weekly,monthly}@.timer"
    probe cron-files 'grep -H . /etc/cron.d/* /etc/cron.*/zfs* /etc/cron.*/sanoid*'
    probe scripts 'cat /usr/lib/zfs-linux/scrub /usr/lib/zfs-linux/trim'
    probe unconfigured 'systemctl start sanoid.service; systemctl show sanoid.service -p Result,ConditionResult,ExecMainStatus; ls -la /etc/sanoid'
    probe others-available 'apt-cache policy zfs-auto-snapshot sanoid'
}

# The service and timer that Zino would write.
ours() {
    mkdir -p $config
    cat >$unit/zino-snapshots.service <<-EOF
	[Service]
	Type=oneshot
	Environment=TZ=UTC
	CacheDirectory=zino-snapshots
	RuntimeDirectory=zino-snapshots
	ExecStart=/usr/sbin/sanoid --configdir $config --cache-dir /var/cache/zino-snapshots --run-dir /run/zino-snapshots --verbose --take-snapshots --prune-snapshots
	EOF
    cat >$unit/zino-snapshots.timer <<-'EOF'
	[Timer]
	OnCalendar=*:0/15
	Persistent=true
	[Install]
	WantedBy=timers.target
	EOF
    systemctl daemon-reload
}

sanoid() {
    local i
    pools
    hold_clock
    ours
    # A zone far from UTC shows which one the names use.
    timedatectl set-timezone Pacific/Auckland
    for i in by-hand autosnap_by-hand_daily backup_daily zfs-auto-snap_daily-2026; do zfs snapshot "probe/media@$i"; done
    { policy probe/media zfs 3 2 && policy 'probe/with space' no 0 2; } >$config/sanoid.conf
    probe first "date; date -u; $run_ours"
    local try=/run/zino-try
    mkdir -p $try
    policy probe/media zfs 3 0 >$try/sanoid.conf
    local preview="env TZ=UTC /usr/sbin/sanoid --configdir $try --cache-dir $try/cache --run-dir $try/run --readonly --verbose --take-snapshots --prune-snapshots"
    probe preview-daily-0 "$preview; echo exit \$?; $snapshots"
    echo 'nonsense = 1' >>$try/sanoid.conf
    probe refused-file "$preview"
    { policy probe/media zfs 3 2 && policy probe/gone zfs 3 2; } >$config/sanoid.conf
    probe missing-dataset "$run_ours"
    policy probe/media zfs 3 2 >$config/sanoid.conf
    zfs create probe/media/new
    zfs hold keep "$(zfs list -H -t snapshot -o name -s creation probe/media | grep _hourly | head -1)"
    zfs clone "$(zfs list -H -t snapshot -o name -s creation probe/media/photos | grep _hourly | head -1)" probe/clone
    for i in 1 2 3 4 5; do
        date -s '+8 days' >/dev/null
        probe "after $((8 * i)) days" "$run_ours"
    done
    policy probe/media zfs 3 0 >$config/sanoid.conf
    # sanoid spares what is not yet a second old.
    sleep 2
    probe daily-0 "$run_ours"
    policy 'probe b' no 1 1 >$config/sanoid.conf
    probe pool-with-space "$run_ours"
    policy probe/media zfs 3 2 >$config/sanoid.conf
}

# Which names sanoid gets right, what an account without rights may preview, and a rename.
names() {
    pools
    hold_clock
    ours
    local try=/run/zino-names name
    mkdir -p $try
    zfs create -p 'probe/with space/child'
    zfs create -p 'probe/media/a child'
    # Old enough that a count of 0 deletes them.
    for name in 'probe/with space' probe/media; do
        zfs snapshot -r "$name@autosnap_2020-01-01_00:00:00_daily"
    done
    sleep 2
    for name in 'probe/with space' probe/media; do
        policy "$name" zfs 1 0 >$config/sanoid.conf
        systemctl clean --what=cache zino-snapshots.service
        probe "recursive $name" "$run_ours"
    done
    policy template_pool zfs 1 1 >$config/sanoid.conf
    probe template-section "$run_ours"
    policy probe/media zfs 3 2 >$config/sanoid.conf
    local preview="--configdir $config --readonly --verbose --take-snapshots --prune-snapshots"
    install -d -o nobody -g nogroup $try/nobody
    probe preview-without-rights "$reader env TZ=UTC /usr/sbin/sanoid $preview --cache-dir $try/nobody/cache --run-dir $try/nobody/run; echo exit \$?"
    probe preview-without-directories "$reader env TZ=UTC /usr/sbin/sanoid $preview; echo exit \$?"
    zfs create probe/moving
    policy probe/moving zfs 3 2 >$config/sanoid.conf
    probe before-rename "$run_ours"
    zfs rename probe/moving probe/moved
    probe after-rename "$run_ours"
    zfs create probe/moving
    probe another-of-the-name "$run_ours; zfs list -Hp -o name,guid -r probe"
}

others() {
    pools
    hold_clock
    [[ -e $config/sanoid.conf ]] || die 'others needs the section sanoid first'
    # The packaged instance keeps less than ours: the shorter retention should win.
    policy probe/media zfs 1 1 >/etc/sanoid/sanoid.conf
    probe ours-before "$run_ours"
    date -s '+3 days' >/dev/null
    probe both "$run_ours; echo ---; systemctl start sanoid.service; systemctl start sanoid-prune.service
        for name in sanoid sanoid-prune; do journalctl -u \$name.service -I -o cat --no-pager | tail -20; done; $snapshots"
    rm /etc/sanoid/sanoid.conf
    if DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends zfs-auto-snapshot >/dev/null; then
        probe auto-snapshot-files 'dpkg -L zfs-auto-snapshot; grep -H . /etc/cron.*/zfs-auto-snapshot /etc/cron.d/zfs-auto-snapshot; zfs get -r com.sun:auto-snapshot probe'
        probe auto-snapshot "zfs-auto-snapshot --verbose --label=daily --keep=2 //; $snapshots; $run_ours"
        apt-get purge -y zfs-auto-snapshot >/dev/null
    else
        echo 'No package zfs-auto-snapshot'
    fi
}

timers() {
    local kind show
    pools
    hold_clock
    # shellcheck disable=SC2016 # Expands in the shell of the probe.
    show='for name in zfs-scrub-monthly@probe.timer zfs-scrub@probe.service; do
        systemctl show "$name" -p LastTriggerUSec,NextElapseUSecRealtime,Result,ActiveState,UnitFileState,ExecMainStartTimestamp; done
        zpool status probe | grep scan; ls -l --time-style=full-iso /var/lib/systemd/timers'
    systemctl enable --now zfs-scrub-monthly@probe.timer
    sleep 3
    probe first-enable "date; $show"
    systemctl disable --now zfs-scrub-monthly@probe.timer
    date -s '+40 days' >/dev/null
    systemctl enable --now zfs-scrub-monthly@probe.timer
    sleep 3
    probe enabled-after-40-days "date; $show"
    probe unprivileged "$reader systemctl show zfs-scrub-monthly@probe.timer -p Unit,TimersCalendar,Persistent,FragmentPath,DropInPaths,LastTriggerUSec,NextElapseUSecRealtime
        $reader systemctl show zfs-scrub@probe.service -p Result,ExecMainStatus,ExecMainStartTimestamp
        $reader systemctl list-timers --all --no-pager --output=json"
    for kind in 'zfs-scrub@probe.service' 'zfs-scrub@nopool.service' "$(systemd-escape --template=zfs-scrub@.service 'probe b')" 'zfs-trim@probe.service'; do
        probe "start $kind" "systemctl start --no-block '$kind'; sleep 5
            systemctl show '$kind' -p ActiveState,Result,ExecMainStatus; journalctl -u '$kind' -o cat --no-pager | tail -8"
    done
    systemctl disable --now zfs-scrub-monthly@probe.timer
}

cron() {
    pools
    hold_clock
    local scan='date; /usr/lib/zfs-linux/scrub; echo exit $?; sleep 2; zpool status probe | grep scan'
    zfs set org.debian:periodic-scrub=disable probe
    date -s '+1 hour' >/dev/null
    probe disabled "zpool status probe | grep scan; $scan"
    zfs inherit org.debian:periodic-scrub probe
    date -s '+1 hour' >/dev/null
    probe inherited "zpool status probe | grep scan; $scan"
    probe trim 'zfs set org.debian:periodic-trim=enable probe; /usr/lib/zfs-linux/trim; echo exit $?; sleep 2; zpool status -t probe
        zfs inherit org.debian:periodic-trim probe'
}

selftest() {
    local name
    cat >$unit/zino-selftest-short@.service <<-'EOF'
	[Service]
	Type=oneshot
	ExecStart=/usr/sbin/smartctl -t short /dev/disk/by-id/%I
	EOF
    systemctl daemon-reload
    # A virtual SCSI disk has no self-test; add an ATA or NVMe disk to the guest to see one that has.
    for name in "${disk[1]##*/}" $(find /dev/disk/by-id -name 'ata-*' -printf '%f\n' | grep -v -- -part) \
        $(find /dev/disk/by-id -name 'nvme-*' -printf '%f\n' | grep -v -- -part) gone; do
        probe "self-test $name" "name=\$(systemd-escape --template=zino-selftest-short@.service '$name'); systemctl start \"\$name\"
            systemctl show \"\$name\" -p Result,ExecMainStatus; journalctl -u \"\$name\" -I -o cat --no-pager | tail -9
            smartctl -j -c -l selftest '/dev/disk/by-id/$name'"
    done
    probe smartd 'systemctl show smartmontools smartd -p Id,ActiveState,ConditionResult,UnitFileState; grep -v "^#" /etc/smartd.conf'
}

before-reboot() {
    local timer
    pools
    ours
    policy probe/media zfs 3 2 >$config/sanoid.conf
    # Without the drop-in the late runs spread over an hour, and each restart draws a new time.
    for timer in zfs-scrub-monthly@probe zfs-trim-weekly@probe; do
        mkdir -p "$unit/$timer.timer.d"
        printf '[Timer]\nRandomizedDelaySec=10s\n' >"$unit/$timer.timer.d/probe.conf"
    done
    systemctl daemon-reload
    systemctl enable --now zfs-scrub-monthly@probe.timer zfs-trim-weekly@probe.timer zino-snapshots.timer
    systemctl start --no-block zfs-scrub@nopool.service
    sleep 5
    probe before "systemctl list-timers --all --no-pager; systemctl show zfs-scrub@nopool.service -p Result; $snapshots"
    # As if the host had been off while every date passed.
    for timer in zfs-scrub-monthly@probe zfs-trim-weekly@probe zino-snapshots; do
        systemctl stop "$timer.timer"
        touch -d '-40 days' "/var/lib/systemd/timers/stamp-$timer.timer"
    done
    echo 'Restart now, then run the section after-reboot.'
}

after-reboot() {
    sleep 20
    late
    systemctl disable --now zfs-scrub-monthly@probe.timer zfs-trim-weekly@probe.timer zino-snapshots.timer
    rm -r "$unit"/zfs-{scrub-monthly,trim-weekly}@probe.timer.d
    systemctl daemon-reload
    # Recreated under the same name: does sanoid see that its snapshots are gone?
    zpool destroy -f probe
    pools
    probe recreated "$run_ours"
    probe recreated-forced "env TZ=UTC /usr/sbin/sanoid --configdir $config --cache-dir /var/cache/zino-snapshots --run-dir /run/zino-snapshots-probe --verbose --force-update --take-snapshots; $snapshots"
    zpool destroy -f probe
    systemctl clean --what=cache zino-snapshots.service
}
late() {
    probe after "date; uptime; systemctl list-timers --all --no-pager
        for name in zfs-scrub@probe.service zfs-trim@probe.service zino-snapshots.service zfs-scrub@nopool.service; do
            systemctl show \$name -p Id,Result,ActiveState,ExecMainStatus,ExecMainStartTimestamp,ConditionResult,ConditionTimestamp; done
        journalctl -b --no-pager -u 'zfs-*@*' -u zino-snapshots.service | tail -40
        journalctl -b -1 --no-pager -u zfs-scrub@nopool.service | tail -5; zpool status probe; $snapshots"
}

for section; do
    case $section in
    packages | sanoid | names | others | timers | cron | selftest | before-reboot | after-reboot) ;;
    *) die "unknown section $section" ;;
    esac
done
for section; do
    : >probes
    "$section"
    jq -s --arg system "$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release | tr -d '"')" '{system: $system, probes: .}' probes >"$results/$section.json"
    echo "Written: $results/$section.json"
done
