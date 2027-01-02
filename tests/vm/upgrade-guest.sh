#!/bin/bash
set -euo pipefail

# shellcheck source=/dev/null # Missing outside the lab guest, so the script ends here.
. /run/zino-lab.sh vdb=pool vdc=mirror1 vdd=mirror2
useradd --create-home --shell /bin/bash alice

# What the host says about its features, as alice reads it.
# shellcheck disable=SC2016 # expanded by the reader's shell
setpriv --reuid=alice --regid=alice --init-groups /bin/bash -c '
for dir in /etc/zfs/compatibility.d /usr/share/zfs/compatibility.d; do
    for file in "$dir"/*; do
        [[ -f $file && ! -L $file ]] || continue
        jq -nc --arg path "$file" --rawfile text "$file" "{path: \$path, text: \$text}"
    done
done' >files
# shellcheck disable=SC2016 # expanded by the reader's shell
setpriv --reuid=alice --regid=alice --init-groups /bin/bash -c '
for dir in /sys/module/zfs/features.pool/*; do
    jq -nc --rawfile name "$dir/uname" --rawfile about "$dir/description" --rawfile active "$dir/activate_on_enable" \
        --arg guid "${dir##*/}" "{guid: \$guid, name: \$name, about: \$about, activate_on_enable: \$active}"
done' >features

truncate -s 256M boot root damaged spare limited early broken
# Old features, and later any feature.
zpool create -m none -o compatibility=openzfs-2.1-linux old /dev/vdb
zpool set compatibility=off old
# Features of a release, limited to a later one.
zpool create -m none -o compatibility=zol-0.8 limited "$PWD/limited"
zpool set compatibility=openzfs-2.1-linux limited
# No feature at all, which shows those that an upgrade makes active.
zpool create -d -m none early "$PWD/early"
# The boot loader reads only the small pool.
zpool create -m none -o compatibility=grub2-2.06 bpool "$PWD/boot"
zfs set mountpoint=/boot bpool
zpool set compatibility=off bpool
zpool create -m none -o compatibility=openzfs-2.1-linux rpool "$PWD/root"
zfs create -o canmount=noauto -o mountpoint=/ rpool/system
zpool set bootfs=rpool/system rpool
zpool set compatibility=off rpool
zpool create -m none -o compatibility=openzfs-2.1-linux damaged mirror "$PWD/damaged" "$PWD/spare"
zpool set compatibility=off damaged
zpool offline damaged "$PWD/spare"
zpool checkpoint damaged
zpool create -m none -o compatibility=openzfs-2.1-linux frozen /dev/vdc
zpool set compatibility=off frozen
zpool export frozen
zpool import -o readonly=on frozen
# `zpool` checks this file when the property is set, and again before an upgrade.
mkdir -p /etc/zfs/compatibility.d
echo async_destroy >/etc/zfs/compatibility.d/zino-lab
zpool create -m none -o compatibility=openzfs-2.1-linux broken "$PWD/broken"
zpool set compatibility=zino-lab broken
echo 'async_destroy no_such_feature' >/etc/zfs/compatibility.d/zino-lab
zpool sync old limited early bpool rpool damaged broken

# Only what Zino reads of it: all properties of all pools would be most of the report.
features_of() {
    probe "$1" alice zpool get -j all
    jq -c '.pools[].properties |= with_entries(select(.key | test("^(guid|health|readonly|compatibility|bootfs|checkpoint)$|@")) | .value |= {value})' \
        < <(jq -r 'select(.name == $name).stdout' --arg name "$1" probes) >kept
    jq -c --arg name "$1" --rawfile kept kept 'if .name == $name then .stdout = $kept else . end' probes >edited
    mv edited probes
}

: >probes
probe version alice zfs version -j
probe mounts alice grep ' /boot ' /proc/self/mounts
probe list alice zpool upgrade
features_of before
probe denied alice zpool upgrade old
for pool in old limited early bpool rpool damaged frozen broken; do
    probe "upgrade-$pool" root zpool upgrade "$pool"
done
features_of after
probe again root zpool upgrade old
probe missing root zpool upgrade missing
sleep 6
zpool sync old
features_of later
probe history root zpool history old

# A pool without its disk waits for it.
sectors=$(blockdev --getsz /dev/vdd)
disk_is() {
    dmsetup load gone --table "0 $sectors $1"
    dmsetup suspend --noflush --nolockfs gone
    dmsetup resume gone
}
dmsetup create gone --table "0 $sectors linear /dev/vdd 0"
zpool create -m /mnt/gone -o failmode=wait -o compatibility=openzfs-2.1-linux gone /dev/mapper/gone
zpool set compatibility=off gone
zpool sync gone
disk_is error
# Without a sync, which would wait as well.
echo data >/mnt/gone/file
for _ in {1..60}; do
    [[ $(zpool list -H -o health gone) != SUSPENDED ]] || break
    sleep 1
done
features_of suspended
probe upgrade-gone root zpool upgrade gone
probe set-gone root zpool set feature@head_errlog=enabled gone
disk_is "linear /dev/vdd 0"
probe clear root zpool clear gone
features_of cleared

jq -n --arg kernel "$(uname -r)" --slurpfile files files --slurpfile features features --slurpfile probes probes \
    '{kernel: $kernel, files: $files, features: $features, probes: $probes}' >/dev/virtio-ports/org.zino.report
