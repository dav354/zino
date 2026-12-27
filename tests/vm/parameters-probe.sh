#!/bin/bash
# Module parameters and boot images in a disposable guest, not the Zino helper.
# Answers the open questions of openspec/changes/edit-module-parameters/design.md; capture.py does not run it.
# Usage: parameters-probe.sh RESULTS SECTION..., where each section writes RESULTS/SECTION.json.
#   Host without pools:       load running image space save, restart, state
#   Host that boots from ZFS: running image space save, restart, state, restart into the older kernel, state
# Before `image`, install a second, older kernel. After `state`, return to the snapshot of the guest.
set -euo pipefail

die() {
    echo "parameters-probe: $*" >&2
    exit 2
}

# It can leave a guest that does not start, so the guest must be marked by hand.
[[ $EUID == 0 && $# -ge 2 ]] || die 'run as root: parameters-probe.sh RESULTS SECTION...'
[[ $(</sys/class/dmi/id/sys_vendor) == QEMU ]] || die 'not a QEMU guest'
[[ -e /root/zino-disposable ]] || die 'touch /root/zino-disposable in a guest with a snapshot first'
command -v jq linux-version >/dev/null || die 'needs jq and linux-base'
export LC_ALL=C
results=$(realpath -m "$1")
shift
mkdir -p "$results"
modprobe zfs
work=$(mktemp -d)
cd "$work"
own=/etc/modprobe.d/zino.conf
parameters=/sys/module/zfs/parameters
running=$(uname -r)
newest=$(linux-version list | linux-version sort | tail -1)
root_type=$(findmnt -no FSTYPE /)

# probe NAME COMMAND: a line of shell, so that redirections into /sys are part of what is recorded.
probe() {
    local name=$1 rc=0 start
    start=$(date +%s%3N)
    echo "Probe: $name"
    timeout 600 bash -c "$2" </dev/null >out 2>err || rc=$?
    jq -nc --arg name "$name" --arg command "$2" --argjson rc "$rc" --argjson ms "$(($(date +%s%3N) - start))" \
        --rawfile out out --rawfile err err \
        '{name: $name, command: $command, exit: $rc, ms: $ms, stdout: $out, stderr: $err}' >>probes
}

limits="grep -E '^(c|c_min|c_max) ' /proc/spl/kstat/zfs/arcstats"
unload='systemctl stop zfs-zed; modprobe -r zfs'

load() {
    local value
    [[ $root_type != zfs && -z $(zpool list -Ho name) ]] || die 'load needs a host without pools'
    # Four files, two directories: the highest name should win, wherever it is.
    echo 'options zfs zfs_txg_timeout=11' >/etc/modprobe.d/aa.conf
    echo 'options zfs zfs_txg_timeout=12' >$own
    echo 'options zfs zfs_txg_timeout=13' >/etc/modprobe.d/zz-probe.conf
    echo 'options zfs zfs_txg_timeout=14' >/usr/lib/modprobe.d/zzz-probe.conf
    echo 'options zfs zfs_txg_timeout=15' >/usr/lib/modprobe.d/zino.conf
    probe order "$unload; modprobe zfs; cat $parameters/zfs_txg_timeout; modprobe -c | grep '^options zfs'"
    probe order-unprivileged "setpriv --reuid=nobody --regid=nogroup --clear-groups modprobe -c | grep '^options zfs'"
    rm /etc/modprobe.d/{aa,zz-probe}.conf /usr/lib/modprobe.d/{zzz-probe,zino}.conf
    for value in no_such=1 zfs_txg_timeout=abc zfs_txg_timeout=0 spa_slop_shift=99 zfs_vdev_raidz_impl=nonsense \
        zfs_arc_max=1000 zio_taskq_read=nonsense 'zio_taskq_read=fixed,1,6 null scale null' \
        '"zio_taskq_read=fixed,1,6 null scale null"' 'zio_taskq_read="fixed,1,6 null scale null"'; do
        echo "options zfs $value" >$own
        probe "load $value" "$unload; modprobe zfs; code=\$?; dmesg | tail -2
            grep -H . $parameters/{zfs_txg_timeout,zfs_arc_max,zio_taskq_read}; $limits; exit \$code"
    done
    rm $own
    probe load-default "$unload; modprobe zfs; systemctl start zfs-zed; $limits"
}

running() {
    local entry name former
    probe versions "zfs version -j; uname -r; dpkg-query -W 'zfs*' 'initramfs*' 'dracut*' 'proxmox-kernel*' 'systemd-boot*'"
    probe modes "stat -c '%a %n' $parameters/*"
    probe meaning 'modinfo -p zfs'
    # What stops the module from loading must be refused here too.
    for entry in zfs_txg_timeout=abc zfs_txg_timeout=0 zfs_txg_timeout=-1 spa_slop_shift=99 \
        zfs_vdev_raidz_impl=nonsense zio_taskq_read=nonsense \
        'zio_taskq_read=fixed,1,6 null scale null' zfs_vdev_raidz_impl=scalar; do
        name=$parameters/${entry%%=*}
        former=$(<"$name")
        probe "write $entry" "cat $name; printf %s '${entry#*=}' >$name; code=\$?; cat $name; exit \$code"
        # Of a selection such as "cycle [fastest] scalar", only the marked word can be written back.
        [[ $former != *'['* ]] || { former=${former#*[} && former=${former%%]*}; }
        printf %s "$former" >"$name" 2>/dev/null || echo "Not restored: ${entry%%=*}"
    done
    # An ignored limit, a real one, 0 alone, and the way back in two writes.
    local c_max
    c_max=$(awk '$1 == "c_max" {print $3}' /proc/spl/kstat/zfs/arcstats)
    for entry in 1000 99999999999999 268435456 0 "$c_max" 0; do
        probe "arc_max $entry" "echo $entry >$parameters/zfs_arc_max; echo exit \$?; cat $parameters/zfs_arc_max; $limits"
    done
}

list="if command -v lsinitramfs >/dev/null; then lsinitramfs"
# partitions: every place that gets an image, as NAME DEVICE.
partitions() {
    ! findmnt -no SOURCE /boot >/dev/null || echo "boot $(findmnt -no SOURCE /boot)"
    [[ ! -e /etc/kernel/proxmox-boot-uuids ]] || while read -r uuid _; do
        echo "$uuid /dev/disk/by-uuid/$uuid"
    done </etc/kernel/proxmox-boot-uuids
}
# Digests of all images, also on boot partitions that are not mounted.
digests() {
    local name device
    sha256sum /boot/initrd.img-*
    while read -r name device; do
        [[ $name != boot ]] || continue
        mkdir -p "$work/mnt"
        mount -o ro "$device" "$work/mnt"
        (cd "$work/mnt" && find . -name 'initrd*' -exec sha256sum {} + | sed "s|\$| on $name|")
        umount "$work/mnt"
    done < <(partitions)
}

image() {
    local kernel name device sampler
    probe system "findmnt -no SOURCE,FSTYPE / /boot /boot/efi; cat /proc/cmdline; linux-version list
        ls -l /boot; readlink -f \$(command -v update-initramfs); [[ -d /sys/firmware/efi ]] && echo efi
        mokutil --sb-state; command -v proxmox-boot-tool && proxmox-boot-tool status && proxmox-boot-tool kernel list
        ls /etc/initramfs/post-update.d /etc/kernel/postinst.d"
    [[ $newest != "$running" || $(linux-version list | wc -l) -gt 1 ]] || echo 'Only one kernel: install an older one too.'
    echo 'options zfs zfs_txg_timeout=12' >$own
    digests >before
    for kernel in $(printf '%s\n' "$newest" "$running" | sort -u); do
        # Peak use of each place while the image is built.
        while read -r name device; do
            mkdir -p "$work/watch-$name"
            mount -o ro "$device" "$work/watch-$name" 2>/dev/null || mount --bind /boot "$work/watch-$name"
        done < <(partitions)
        while :; do
            # /var/tmp too, where the image is put together.
            df -B1 --output=target,avail /var/tmp "$work"/watch-* 2>/dev/null | tail -n +2 || true
            sleep 0.1
        done >"free-$kernel" &
        sampler=$!
        probe "build $kernel" "update-initramfs -u -k $kernel"
        kill "$sampler"
        wait "$sampler" || true
        for name in "$work"/watch-*; do
            [[ ! -d $name ]] || { umount "$name" && rmdir "$name"; }
        done
        probe "free $kernel" "sort -k1,1 -k2,2n free-$kernel | awk '{if (\$1 != last) print \"least\", \$0; last = \$1; line = \$0}'
            tail -n \$(ls -d watch-* 2>/dev/null | wc -l) free-$kernel; head -3 free-$kernel"
        digests >after
        probe "changed $kernel" 'diff before after'
        cp after before
    done
    for kernel in $(linux-version list); do
        probe "contents $kernel" "$list /boot/initrd.img-$kernel; else lsinitrd /boot/initrd.img-$kernel; fi |
            grep -E 'modprobe\.d/|/zfs\.ko|/spl\.ko'"
    done
    rm $own
    probe rebuilt "for kernel in \$(printf '%s\n' $newest $running | sort -u); do update-initramfs -u -k \$kernel; done"
}

space() {
    local name device mount leave size
    size=$(($(stat -c %s "/boot/initrd.img-$running") / 1048576 + 1))
    while read -r name device; do
        mount=$work/fill
        mkdir -p "$mount"
        if [[ $name == boot ]]; then
            mount --bind /boot "$mount"
        else
            # Candidates for reading the free space of a partition that is not mounted.
            probe "read-only $name" "sha256sum $device; unshare -m sh -c 'mount -o ro $device $mount && stat -f $mount'; sha256sum $device"
            mount "$device" "$mount"
        fi
        # MiB left free: too little for one image, for one, and for the old and the new one.
        for leave in $((size / 2)) $((size + 8)) $((2 * size + 8)); do
            local free=$(($(df -B1M --output=avail "$mount" | tail -1)))
            if ((free <= leave)); then
                echo "Skipped: $name has only $free MiB, wanted $leave"
                continue
            fi
            dd if=/dev/zero of="$mount/zino-fill" bs=1M count=$((free - leave)) conv=fsync status=none
            sync
            probe "leave $leave of $size MiB on $name" "df -B1 $mount; ls -l $mount; sha256sum /boot/initrd.img-$running
                update-initramfs -u -k $running; code=\$?; df -B1 $mount; ls -l $mount; sha256sum /boot/initrd.img-$running
                find $mount -name 'initrd*' -exec sha256sum {} +; exit \$code"
            rm "$mount/zino-fill"
            sync
            probe "repair $name" "update-initramfs -u -k $running"
        done
        umount "$mount"
    done < <(partitions)
}

save() {
    echo 'options zfs zfs_txg_timeout=12 zfs_arc_max=268435456' >$own
    probe save "for kernel in \$(printf '%s\n' $newest $running | sort -u); do update-initramfs -u -k \$kernel || exit; done"
    # Not in the image: after the restart, 13 means that the module read the file and not its copy in the image.
    echo 'options zfs zfs_txg_timeout=13 zfs_arc_max=268435456' >$own
    echo 'Restart now, then run the section state.'
}

# Read only. Kept per kernel, because it runs after each restart.
state() {
    probe state "uname -r; grep -H . $parameters/{zfs_txg_timeout,zfs_arc_max}; $limits; cat $own; journalctl -b -k --no-pager | grep -iE 'zfs|spl' | head -20"
}

for section; do
    case $section in
    load | running | image | space | save | state) ;;
    *) die "unknown section $section" ;;
    esac
done
for section; do
    : >probes
    "$section"
    target=$results/$section.json
    [[ $section != state ]] || target=$results/state-$running.json
    jq -s --arg system "$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release | tr -d '"')" --arg root "$root_type" \
        '{system: $system, root: $root, probes: .}' probes >"$target"
    echo "Written: $target"
done
