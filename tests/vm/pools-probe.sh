#!/bin/bash
# Native pool and disk contract in a disposable guest, not the Zino helper. See README.md.
# Belongs to the postponed openspec/changes/add-pool-management/design.md; capture.py does not run it.
# Usage: pools-probe.sh RESULTS SECTION..., where each section writes RESULTS/SECTION.json.
set -euo pipefail

die() {
    echo "pools-probe: $*" >&2
    exit 2
}

# Never touch storage outside a disposable guest with exactly these serials.
[[ $EUID == 0 && $# -ge 2 ]] || die 'run as root: pools-probe.sh RESULTS SECTION...'
[[ $(</sys/class/dmi/id/sys_vendor) == QEMU ]] || die 'not a QEMU guest'
declare -a disk
for n in {1..16}; do
    printf -v serial 'zino-%02d' "$n"
    disk[n]=/dev/disk/by-id/scsi-0QEMU_QEMU_HARDDISK_drive-scsi$n
    # Only the read-only state section accepts a pulled or swapped disk.
    [[ ${*:2} != state ]] || continue
    found=$(udevadm info -q property --property=ID_SCSI_SERIAL --value "${disk[n]}") || die "slot $n is missing"
    [[ $found == "$serial" ]] || die "slot $n has serial $found, wanted $serial"
done
root_disk=/dev/$(lsblk -no PKNAME "$(findmnt -no SOURCE /)")
export LC_ALL=C
umask 022
results=$(realpath -m "$1")
shift
mkdir -p "$results"
modprobe zfs
id alice &>/dev/null || useradd --create-home --shell /bin/bash alice
work=$(mktemp -d)
chmod 0755 "$work"
cd "$work"

probe() {
    local name=$1 user=$2 rc=0 start
    shift 2
    local run=(env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin)
    if [[ $user == alice ]]; then
        run=(setpriv --reuid=alice --regid=alice --init-groups "${run[@]}")
    fi
    start=$(date +%s%3N)
    timeout 60 "${run[@]}" "$@" </dev/null >out 2>err || rc=$?
    jq -nc --arg name "$name" --arg user "$user" --argjson rc "$rc" --rawfile out out --rawfile err err \
        --argjson ms "$(($(date +%s%3N) - start))" \
        --args '{name: $name, user: $user, argv: $ARGS.positional, exit: $rc, ms: $ms, stdout: $out, stderr: $err}' \
        -- "$@" >>probes
}
both() {
    local name=$1
    shift
    probe "$name-alice" alice "$@"
    probe "$name-root" root "$@"
}

blank() { # SLOT...
    local n size
    for n; do
        blkdiscard -f "${disk[n]}" 2>/dev/null
        # A thin volume can keep its last blocks, and with them a backup GPT.
        size=$(blockdev --getsize64 "${disk[n]}")
        dd if=/dev/zero of="${disk[n]}" bs=1M count=1 seek="$((size / 1048576 - 1))" conv=fsync status=none
    done
    udevadm settle
}

# Release and blank the sixteen data disks. Pools outside the probe* names stop the script.
clean() {
    local pool path
    echo 0 >/sys/module/zfs/parameters/zfs_scan_suspend_progress
    echo 0 >/sys/module/zfs/parameters/raidz_expand_max_reflow_bytes
    while read -r path _; do
        case $path in /dev/zd* | "$(readlink -f "${disk[4]}")"*) swapoff "$path" ;; esac
    done < <(tail -n +2 /proc/swaps)
    zfs unshare -a
    # A parent mounted after its child hides it from zfs unmount.
    while read -r path; do
        umount -l "$path"
    done < <(findmnt -rnt zfs -o TARGET | grep ^/srv/probe | tac)
    for path in /mnt/probe-client /mnt/probe-fs; do
        ! mountpoint -q "$path" || umount "$path"
    done
    for pool in $(zpool list -Ho name); do
        [[ $pool == probe* ]] || die "unexpected pool $pool"
        zpool destroy -f "$pool"
    done
    ! dmsetup info probe-crypt &>/dev/null || dmsetup remove probe-crypt
    ! vgs probevg &>/dev/null || vgremove -qqfy probevg
    [[ ! -e /dev/md/probe ]] || mdadm --quiet --stop /dev/md/probe
    rm -rf /srv/probe /etc/modprobe.d/zino-probe.conf
    udevadm settle
    blank "${!disk[@]}"
}

ends() { # Digest of the first and last 4 MiB, where labels and tables live.
    local size
    size=$(blockdev --getsize64 "$1")
    { dd if="$1" bs=1M count=4 && dd if="$1" bs=1M skip="$((size / 1048576 - 4))"; } 2>/dev/null | sha256sum
}

columns=NAME,PATH,KNAME,PKNAME,TYPE,SIZE,PHY-SEC,LOG-SEC,ROTA,TRAN,SERIAL,WWN,MODEL,RO,RM,MOUNTPOINTS,FSTYPE,LABEL,UUID,PTTYPE,PARTTYPE

inventory() {
    local n name
    # One disk per state a protection check has to recognise; 1 and 16 stay blank.
    sfdisk -q "${disk[2]}" <<<$'label: gpt\n,,L'
    sfdisk -q "${disk[3]}" <<<'label: dos'
    sfdisk -q "${disk[4]}" <<<$'label: gpt\n,1G,S'
    udevadm settle
    mkswap -q "${disk[4]}-part1"
    swapon "${disk[4]}-part1"
    mkfs.ext4 -qF "${disk[5]}"
    mkdir -p /mnt/probe-fs
    mount "${disk[5]}" /mnt/probe-fs
    mkfs.ext4 -qF "${disk[6]}"
    pvcreate -qq "${disk[7]}"
    vgcreate -qq probevg "${disk[7]}"
    lvcreate -qqy -L 64M -n probelv probevg
    dmsetup create probe-crypt --table "0 2048 linear $(readlink -f "${disk[8]}") 0"
    mdadm --quiet --create /dev/md/probe --run --level=1 --raid-devices=2 --metadata=1.2 "${disk[9]}" missing
    zpool create probe-live "${disk[10]}" spare "${disk[11]}"
    zfs create -V 64M probe-live/swap
    udevadm settle
    mkswap -q /dev/zvol/probe-live/swap
    swapon /dev/zvol/probe-live/swap
    zpool create probe-exported "${disk[12]}"
    zpool export probe-exported
    zpool create probe-gone "${disk[13]}"
    zpool destroy probe-gone
    # A former pool that lost only the start of the disk, and one cleared the documented way.
    zpool create probe-cut "${disk[14]}"
    zpool destroy probe-cut
    dd if=/dev/zero of="${disk[14]}" bs=1M count=10 conv=fsync status=none
    zpool create probe-cleared "${disk[15]}"
    zpool destroy probe-cleared
    zpool labelclear -f "${disk[15]}-part1"
    partprobe "${disk[14]}" "${disk[15]}" 2>/dev/null || blockdev --rereadpt "${disk[14]}"
    udevadm settle

    both lsblk-design lsblk -J -b -o NAME,PATH,KNAME,TYPE,SIZE,PHY-SEC,LOG-SEC,ROTA,TRAN,SERIAL,WWN,MOUNTPOINTS,FSTYPE,PTTYPE,HOLDERS
    both lsblk lsblk -J -b -o "$columns"
    both by-id ls -l /dev/disk/by-id
    both swaps cat /proc/swaps
    both mounts findmnt -J -o TARGET,SOURCE,FSTYPE,MAJ:MIN
    both members zpool status -jP
    both holders sh -c 'ls -d /sys/block/*/holders/* /sys/block/*/*/holders/*'
    both import zpool import -d /dev/disk/by-id
    for n in "${!disk[@]}"; do
        both "blkid-$n" blkid -p -o export "${disk[n]}"
        both "wipefs-$n" wipefs -n -J "${disk[n]}"
        probe "exclusive-$n" root python3 -c 'import os, sys; os.close(os.open(sys.argv[1], os.O_RDONLY | os.O_EXCL))' "${disk[n]}"
    done
    both blkid-system blkid -p -o export "$root_disk"
    both wipefs-system wipefs -n -J "$root_disk"
    probe exclusive-system root python3 -c 'import os, sys; os.close(os.open(sys.argv[1], os.O_RDONLY | os.O_EXCL))' "$root_disk"
    both udev-1 udevadm info -q property "${disk[1]}"
    name=$(basename "$(readlink -f "${disk[1]}")")
    both sysfs-1 sh -c "cd /sys/block/$name && cat size ro queue/physical_block_size queue/logical_block_size diskseq device/wwid; od -An -c device/vpd_pg80"
    # udev keeps its last answer: write a signature without a change event, then compare.
    udevadm control --stop-exec-queue
    mkfs.ext4 -qF "${disk[1]}"
    both stale-lsblk lsblk -J -o NAME,FSTYPE,PTTYPE "${disk[1]}"
    probe stale-blkid root blkid -p -o export "${disk[1]}"
    udevadm control --start-exec-queue
    udevadm settle
}

create() {
    local free=("${disk[@]:1:12}") layout n
    local small4k=${disk[16]} phys4k=${disk[15]} big=("${disk[13]}" "${disk[14]}")
    ends "${free[0]}" >before
    both dry-stripe zpool create -n -- probe "${free[@]:0:2}"
    both dry-mirror zpool create -n -- probe mirror "${free[@]:0:2}"
    probe dry-mirrors root zpool create -n -- probe mirror "${free[@]:0:2}" mirror "${free[@]:2:2}"
    probe dry-mirror3 root zpool create -n -- probe mirror "${free[@]:0:3}"
    probe dry-raidz1 root zpool create -n -- probe raidz1 "${free[@]:0:3}"
    probe dry-raidz2 root zpool create -n -- probe raidz2 "${free[@]:0:4}"
    probe dry-raidz3 root zpool create -n -- probe raidz3 "${free[@]:0:5}"
    probe dry-raidz-short root zpool create -n -- probe raidz2 "${free[@]:0:2}"
    probe dry-raidz-minimum root zpool create -n -- probe raidz2 "${free[@]:0:3}"
    probe dry-spare root zpool create -n -- probe mirror "${free[@]:0:2}" spare "${free[2]}"
    probe dry-mixed-size root zpool create -n -- probe mirror "${free[0]}" "${big[0]}"
    probe dry-mixed-size-raidz root zpool create -n -- probe raidz1 "${free[@]:0:2}" "${big[0]}"
    probe dry-mixed-sector root zpool create -n -- probe mirror "${free[0]}" "$small4k"
    probe dry-mixed-width root zpool create -n -- probe mirror "${free[@]:0:2}" mirror "${free[@]:2:3}"
    probe dry-mixed-kind root zpool create -n -- probe mirror "${free[@]:0:2}" raidz1 "${free[@]:2:3}"
    probe dry-mirror-one root zpool create -n -- probe mirror "${free[0]}"
    probe dry-twice root zpool create -n -- probe mirror "${free[0]}" "${free[0]}"
    probe dry-twice-alias root zpool create -n -- probe mirror "${free[0]}" "$(readlink -f "${free[0]}")"
    probe dry-system root zpool create -n -- probe "$root_disk"
    probe dry-missing root zpool create -n -- probe /dev/disk/by-id/scsi-missing
    probe dry-options root zpool create -n -o ashift=12 -o compatibility=openzfs-2.2-linux -o autotrim=on -m /srv/probe -- probe mirror "${free[@]:0:2}"
    probe dry-bad-ashift root zpool create -n -o ashift=99 -- probe "${free[0]}"
    probe dry-small-ashift root zpool create -n -o ashift=9 -- probe "$small4k"
    probe dry-bad-compat root zpool create -n -o compatibility=missing-file -- probe "${free[0]}"
    probe dry-reserved root zpool create -n -- mirror "${free[0]}"
    probe dry-bad-name root zpool create -n -- 1probe "${free[0]}"
    mkdir -p /srv/probe/full
    touch /srv/probe/full/file
    probe dry-mountpoint-full root zpool create -n -m /srv/probe/full -- probe "${free[0]}"
    for n in 1 2 3; do
        probe "stable-$n" root zpool create -n -- probe raidz1 "${free[@]:0:3}" raidz1 "${free[@]:3:3}"
    done
    ends "${free[0]}" >after
    probe dry-wrote-nothing root cmp "$work/before" "$work/after"
    # Without the dry run first, the same refusal comes after the disk was partitioned.
    probe real-mountpoint-full root zpool create -m /srv/probe/full -- probe "${free[0]}"
    probe real-failed-left root wipefs -n -J "${free[0]}"

    clean
    # Sizes and ashift of real pools, to check the capacity formula.
    for layout in "one:${free[0]}" "mirror:mirror ${free[*]:0:2}" "mirrors:mirror ${free[*]:0:2} mirror ${free[*]:2:2}" \
        "raidz1:raidz1 ${free[*]:0:3}" "raidz1x4:raidz1 ${free[*]:0:4}" "raidz2:raidz2 ${free[*]:0:4}" "raidz3:raidz3 ${free[*]:0:5}" \
        "raidz1-mixed:-f raidz1 ${free[*]:0:2} ${big[0]}" "mirror-mixed:-f mirror ${free[0]} ${big[0]}" "phys4k:$phys4k" "log4k:$small4k" \
        "mixed-sector:-f mirror ${free[0]} $small4k" "forced9:-o ashift=9 $phys4k" "forced9-log4k:-o ashift=9 $small4k" "forced12:-o ashift=12 ${free[0]}"; do
        read -ra args <<<"${layout#*:}"
        local options=()
        while [[ ${args[0]} == -* ]]; do
            if [[ ${args[0]} == -o ]]; then
                options+=("${args[@]:0:2}")
                args=("${args[@]:2}")
            else
                options+=("${args[0]}")
                args=("${args[@]:1}")
            fi
        done
        probe "real-${layout%%:*}" root zpool create "${options[@]}" -m none -- probe "${args[@]}"
        if zpool list probe &>/dev/null; then
            probe "size-${layout%%:*}" alice zpool list -jpv probe
            probe "space-${layout%%:*}" alice zfs list -jp -o used,available probe
            probe "ashift-${layout%%:*}" alice zpool get -Hp -o name,value,source ashift probe all-vdevs
            zpool destroy probe
        fi
    done

    # What native checks say about disks that are not blank.
    clean
    mkfs.ext4 -qF "${disk[5]}"
    sfdisk -q "${disk[2]}" <<<$'label: gpt\n,,L'
    sfdisk -q "${disk[4]}" <<<$'label: gpt\n,1G,S'
    udevadm settle
    mkswap -q "${disk[4]}-part1"
    swapon "${disk[4]}-part1"
    pvcreate -qq "${disk[7]}"
    dmsetup create probe-crypt --table "0 2048 linear $(readlink -f "${disk[8]}") 0"
    zpool create -m none probe-live mirror "${disk[10]}" "${disk[11]}"
    zpool create -m none probe-exported "${disk[12]}"
    zpool export probe-exported
    zpool create -m none probe-gone "${disk[6]}"
    zpool destroy probe-gone
    udevadm settle
    local state
    for state in 2:partitioned 4:swap 5:ext4 6:destroyed 7:lvm 8:mapped 10:member 12:exported; do
        n=${state%%:*}
        probe "used-${state#*:}" root zpool create -n -- probe "${disk[n]}"
        # Forced only as a dry run, to see which checks -f skips.
        probe "forced-${state#*:}" root zpool create -n -f -- probe "${disk[n]}"
    done
    probe used-alice-member alice zpool create -n -- probe "${disk[10]}"
    probe used-alice-ext4 alice zpool create -n -- probe "${disk[5]}"
    probe dry-name-taken root zpool create -n -- probe-live "${disk[1]}"
    # The plain command for a disk with an empty partition table and for a destroyed pool.
    probe real-destroyed root zpool create -m none -- probe-again "${disk[6]}"
    probe real-partitioned root zpool create -m none -- probe-part "${disk[2]}"

    probe add-stripe root zpool add -n -- probe-live "${disk[1]}"
    probe add-stripe-forced root zpool add -n -f -- probe-live "${disk[1]}"
    both add-mirror zpool add -n -- probe-live mirror "${disk[1]}" "${disk[3]}"
    probe add-mirror3 root zpool add -n -- probe-live mirror "${disk[1]}" "${disk[3]}" "${disk[9]}"
    probe add-raidz1 root zpool add -n -- probe-live raidz1 "${disk[1]}" "${disk[3]}" "${disk[9]}"
    probe add-raidz2 root zpool add -n -- probe-live raidz2 "${disk[1]}" "${disk[3]}" "${disk[9]}" "${disk[13]}"
    probe add-spare root zpool add -n -- probe-live spare "${disk[1]}"
    probe add-member root zpool add -n -- probe-live mirror "${disk[10]}" "${disk[1]}"
    probe add-ashift root zpool add -n -- probe-live mirror "${disk[15]}" "${disk[16]}"
    probe real-add-ashift root zpool add -- probe-live mirror "${disk[15]}" "${disk[16]}"
    probe real-add-ashift-left root wipefs -n -J "${disk[15]}"
    probe real-add-alice alice zpool add -- probe-live mirror "${disk[1]}" "${disk[3]}"
    probe real-add-stripe root zpool add -- probe-live "${disk[1]}"
    probe real-add-mirror root zpool add -- probe-live mirror "${disk[1]}" "${disk[3]}"
    probe add-status alice zpool status -jpP probe-live
    probe add-remove root zpool remove -n -- probe-live mirror-1
    probe size-floor root zfs list -Hpo name,used,available probe-live
}

guid() { zpool get -Hpo value guid "$1"; }
settle_scan() { # Wait for resilvers, bounded.
    timeout 60 zpool wait -t resilver "$1"
}

import() {
    local a b key other=0x5a465355
    zpool create -m none probe-solo "${disk[1]}"
    zpool create -m none probe-mirror mirror "${disk[2]}" "${disk[3]}"
    zpool create -m none probe-raidz raidz1 "${disk[4]}" "${disk[5]}" "${disk[6]}"
    zpool create -m none probe-dup "${disk[7]}"
    a=$(guid probe-dup)
    zpool export probe-dup
    zpool create -m none probe-dup "${disk[8]}"
    b=$(guid probe-dup)
    zpool export probe-solo probe-mirror probe-raidz probe-dup
    both scan zpool import
    both scan-by-id zpool import -d /dev/disk/by-id
    both scan-json zpool import -j -d /dev/disk/by-id
    probe scan-one-disk root zpool import -d "${disk[1]}"
    probe scan-again root zpool import -d /dev/disk/by-id
    probe label root zdb -l "${disk[1]}-part1"
    probe import-alice alice zpool import -N -d /dev/disk/by-id -- "$a"
    probe import-dup-name root zpool import -N -d /dev/disk/by-id -- probe-dup
    probe import-dup-guid root zpool import -N -d /dev/disk/by-id -- "$a"
    probe import-dup-taken root zpool import -N -d /dev/disk/by-id -- "$b"
    probe scan-taken root zpool import -d /dev/disk/by-id
    probe import-guid-same-name root zpool import -N -d /dev/disk/by-id -- "$b" probe-dup
    probe import-guid-renamed root zpool import -N -d /dev/disk/by-id -- "$b" probe-dup2
    probe dup-list alice zpool list -Hpo name,guid
    probe import-unknown-guid root zpool import -N -d /dev/disk/by-id -- 1234567890
    probe import-twice root zpool import -N -d /dev/disk/by-id -- "$a"

    # Missing devices: one of a mirror, one and two of a RAIDZ1.
    blank 3 4
    probe scan-degraded root zpool import -d /dev/disk/by-id
    probe import-degraded root zpool import -N -d /dev/disk/by-id -- probe-mirror
    probe degraded-status alice zpool status -jpP probe-mirror
    blank 5
    probe scan-lost root zpool import -d /dev/disk/by-id
    probe import-lost root zpool import -N -d /dev/disk/by-id -- probe-raidz

    # Host identity. The copy of a live disk looks like a pool whose host crashed.
    foreign() { # NAME WRITER READER
        echo "$2" >/sys/module/spl/parameters/spl_hostid
        # No transaction group may land while the disk is copied.
        echo 600 >/sys/module/zfs/parameters/zfs_txg_timeout
        zpool create -m none probe-host "${disk[9]}"
        zpool sync probe-host
        blockdev --flushbufs "${disk[9]}"
        dd if="${disk[9]}" of="${disk[10]}" bs=4M conv=fsync status=none
        echo 5 >/sys/module/zfs/parameters/zfs_txg_timeout
        zpool destroy probe-host
        blank 9
        partprobe "${disk[9]}" "${disk[10]}"
        udevadm settle
        echo "$3" >/sys/module/spl/parameters/spl_hostid
        probe "host-$1-label" root sh -c "zdb -l '${disk[10]}-part1' | grep -E 'host|state'"
        probe "host-$1-scan" root zpool import -d /dev/disk/by-id
        probe "host-$1-import" root zpool import -N -d /dev/disk/by-id -- probe-host
        if ! zpool list probe-host &>/dev/null; then
            probe "host-$1-forced" root zpool import -f -N -d /dev/disk/by-id -- probe-host
        fi
        zpool destroy probe-host
        blank 10
    }
    local before
    before=$(</sys/module/spl/parameters/spl_hostid)
    probe hostid alice sh -c 'hostid; cat /sys/module/spl/parameters/spl_hostid; cat /etc/hostid | od -An -tx4'
    foreign none-none 0 0
    foreign none-set 0 "$((other))"
    foreign set-none "$((other))" 0
    foreign set-same "$((other))" "$((other))"
    foreign set-other "$((other))" 305419896
    echo "$before" >/sys/module/spl/parameters/spl_hostid

    # Mounting one dataset at a time after an import without mounts.
    key=$work/key
    head -c 32 /dev/urandom >"$key"
    mkdir -p /srv/probe/full /srv/probe/real
    touch /srv/probe/full/file
    ln -s real /srv/probe/link
    zpool create -m /srv/probe/pool probe-mount "${disk[11]}"
    zfs create probe-mount/plain
    zfs create -p probe-mount/parent/child
    zfs create -u -o mountpoint=/srv/probe/full probe-mount/full
    zfs create -u -o mountpoint=/srv/probe/link probe-mount/link
    zfs create -o canmount=off probe-mount/off
    zfs create -u -o canmount=noauto probe-mount/noauto
    zfs create -o mountpoint=legacy probe-mount/legacy
    zfs create -o mountpoint=none probe-mount/none
    zfs create -o encryption=on -o keyformat=raw -o keylocation="file://$key" probe-mount/locked
    zfs create -o sharenfs=ro=127.0.0.1 probe-mount/shared
    zpool export probe-mount
    rm -- "$key"
    probe mount-import root zpool import -N -d /dev/disk/by-id -- probe-mount
    probe mount-list alice zfs list -jp -r -o canmount,mountpoint,mounted,keystatus,overlay,sharenfs probe-mount
    probe mount-alice alice zfs mount -- probe-mount/plain
    for a in parent/child parent plain full link off noauto legacy none locked shared; do
        probe "mount-${a//\//-}" root zfs mount -- "probe-mount/$a"
    done
    probe mount-root root zfs mount -- probe-mount
    probe mount-twice root zfs mount -- probe-mount/plain
    probe mount-table alice findmnt -J -t zfs -o TARGET,SOURCE
    probe mount-hidden alice ls -A /srv/probe/full
    probe mount-result alice zfs list -Hp -r -o name,mounted,mountpoint probe-mount
    probe mount-exports root exportfs -s
    probe mount-share root zfs share -- probe-mount/shared
    probe mount-exports-after root exportfs -s
    zfs unmount probe-mount/full
    zfs set overlay=off probe-mount/full
    probe mount-overlay-off root zfs mount -- probe-mount/full
}

export_() {
    local pid
    zpool create -m /srv/probe/pool probe-out mirror "${disk[1]}" "${disk[2]}"
    zfs create probe-out/a
    zfs create probe-out/busy
    zfs create probe-out/z
    zfs create -V 128M probe-out/volume
    mounted() { probe "$1" alice zfs list -Hp -r -o name,mounted probe-out; }
    probe export-alice alice zpool export -- probe-out
    (cd /srv/probe/pool/busy && exec sleep 600) &
    pid=$!
    sleep 0.5
    both consumers fuser -vm /srv/probe/pool/busy
    probe consumers-cwd alice readlink "/proc/$pid/cwd"
    mounted before-busy
    probe export-busy root zpool export -- probe-out
    mounted after-busy
    kill "$pid"
    wait "$pid" || true
    zfs mount -a

    # A local NFS client keeps a file open on the share.
    zfs set sharenfs=rw=127.0.0.1,no_root_squash probe-out/a
    mkdir -p /mnt/probe-client
    if timeout 20 mount -t nfs -o vers=4.2,soft,timeo=20,retrans=1 127.0.0.1:/srv/probe/pool/a /mnt/probe-client; then
        exec 7>/mnt/probe-client/open
        both exports exportfs -s
        both etab cat /var/lib/nfs/etab
        both nfs-clients sh -c 'cat /proc/fs/nfsd/clients/*/info'
        probe nfs-fuser root fuser -vm /srv/probe/pool/a
        probe export-nfs root zpool export -- probe-out
        mounted after-nfs || true
        probe nfs-after root exportfs -s
        exec 7>&- || true
        umount -f -l /mnt/probe-client || true
        # The server keeps the file open for its lost client.
        systemctl restart nfs-server
    else
        echo 'NFS mount failed, skipped' >&2
    fi
    if ! zpool list probe-out &>/dev/null; then zpool import -d /dev/disk/by-id probe-out; fi
    zfs set sharenfs=off probe-out/a
    dd if=/dev/urandom of=/srv/probe/pool/z/data bs=1M count=64 status=none
    zpool sync probe-out
    echo 1 >/sys/module/zfs/parameters/zfs_scan_suspend_progress
    zpool scrub probe-out
    probe export-scrub root zpool export -- probe-out
    probe export-again root zpool import -N -d /dev/disk/by-id -- probe-out
    probe scrub-resumes alice zpool status -jpt probe-out
    probe unmounted-export root zpool export -- probe-out
    echo 0 >/sys/module/zfs/parameters/zfs_scan_suspend_progress
}

# Exporting under an open zvol can hang in the kernel, so these sections need a reset afterwards.
hang() { # USE: swap, mounted or opened
    local pid rc=running
    local volume=/dev/zvol/probe-hang/volume
    zpool create -m none probe-hang "${disk[1]}"
    zpool create -m none probe-other "${disk[2]}"
    zfs create -V 128M probe-hang/volume
    udevadm settle
    case $1 in
    swap) mkswap -q "$volume" && swapon "$volume" ;;
    mounted) mkfs.ext4 -qF "$volume" && mkdir -p /mnt/probe-fs && mount "$volume" /mnt/probe-fs ;;
    opened) exec 8<"$volume" ;;
    esac
    both link readlink -f "$volume"
    both swaps cat /proc/swaps
    both mounts findmnt -J -t ext4 -o TARGET,SOURCE
    both fuser fuser -v "$volume"
    zpool export -- probe-hang >export.out 2>export.err 8<&- &
    pid=$!
    sleep 15
    if kill -0 "$pid" 2>/dev/null; then
        kill -KILL "$pid"
        sleep 2
        probe export-stuck root sh -c "ps -o stat,args -p $pid; cat /proc/$pid/stack /proc/swaps"
    else
        wait "$pid" && rc=0 || rc=$?
    fi
    probe export-result root sh -c "echo $rc; cat '$work/export.out' '$work/export.err'"
    probe list-after alice zpool list -Hpo name,health
    probe volume-after root sh -c "ls -l /dev/zvol/probe-hang; head -c 16 '$volume' | od -c"
    if [[ $1 == swap ]]; then
        (swapoff "$volume" >off 2>&1 || true) &
        sleep 5
        probe swapoff root cat off
    fi
    exec 8<&-
    sleep 3
    probe released root sh -c "ps -o stat,args -p $pid; zpool list -Hpo name,health"
}

fill() { # POOL MiB: incompressible data, so a resilver has work.
    dd if=/dev/urandom of="/srv/probe/$1/data" bs=1M count="$2" status=none
    zpool sync "$1"
}
vdev() { # POOL SLOT: GUID of the member in a slot.
    zpool status -jpP "$1" | jq -r --arg path "${disk[$2]}-part1" \
        '[.. | objects | select(.path? == $path) | .guid][0]'
}

devices() {
    local a b c
    local suspend=/sys/module/zfs/parameters/zfs_scan_suspend_progress
    zpool create -m /srv/probe/probe-m probe-m mirror "${disk[1]}" "${disk[2]}"
    fill probe-m 300
    a=$(vdev probe-m 1)
    b=$(vdev probe-m 2)
    state() { probe "$1" alice zpool status -jpPt "${2:-probe-m}"; }
    probe offline-alice alice zpool offline -- probe-m "$a"
    probe offline root zpool offline -- probe-m "$a"
    state offline-state
    probe offline-last root zpool offline -- probe-m "$b"
    probe detach-last root zpool detach -- probe-m "$b"
    fill probe-m 200
    echo 1 >"$suspend"
    probe online root zpool online -- probe-m "$a"
    state online-resilver
    probe offline-source root zpool offline -- probe-m "$b"
    probe detach-source root zpool detach -- probe-m "$b"
    state detach-source-state
    echo 0 >"$suspend"
    settle_scan probe-m
    state online-done
    if [[ $(vdev probe-m 2) == null ]]; then zpool attach probe-m "$a" "${disk[2]}" && settle_scan probe-m; fi
    b=$(vdev probe-m 2)

    # A member that returns errors instead of being offline.
    zinject -d "${disk[1]}-part1" -A fault probe-m >/dev/null
    state fault-state
    probe fault-offline-good root zpool offline -- probe-m "$b"
    probe fault-detach-good root zpool detach -- probe-m "$b"
    probe fault-replace root zpool replace -- probe-m "$a" "${disk[3]}"
    settle_scan probe-m || true
    state fault-replaced
    # The old member leaves a moment after the resilver has finished.
    sleep 10
    state fault-replaced-later
    zinject -c all >/dev/null

    a=$(vdev probe-m 3)
    b=$(vdev probe-m 2)
    probe replace-small root zpool replace -- probe-m "$a" "${disk[4]}"
    settle_scan probe-m || true
    zpool create -m /srv/probe/probe-big probe-big "${disk[13]}"
    probe replace-smaller root zpool replace -- probe-big "$(vdev probe-big 13)" "${disk[5]}"
    probe replace-smaller-left root wipefs -n -J "${disk[5]}"
    probe replace-busy root zpool replace -- probe-m "$b" "${disk[13]}"
    probe replace-self root zpool replace -- probe-m "$b" "${disk[2]}"
    mkfs.ext4 -qF "${disk[6]}"
    probe replace-ext4 root zpool replace -- probe-m "$b" "${disk[6]}"
    probe replace-unknown root zpool replace -- probe-m 12345 "${disk[5]}"
    echo 1 >"$suspend"
    probe replace-running root zpool replace -- probe-m "$b" "${disk[5]}"
    state replace-state
    c=$(vdev probe-m 5)
    probe replace-again root zpool replace -- probe-m "$(vdev probe-m 4)" "${disk[7]}"
    state replace-two-state
    probe replace-cancel root zpool detach -- probe-m "$c"
    state replace-cancelled
    echo 0 >"$suspend"
    settle_scan probe-m || true
    probe attach root zpool attach -- probe-m "$b" "${disk[8]}"
    settle_scan probe-m || true
    state attach-state
    probe detach root zpool detach -- probe-m "$b"
    state detach-state
    probe detached-label root sh -c "zdb -l '${disk[2]}-part1' | head -20"
    probe detached-import root zpool import -d "${disk[2]}-part1"

    probe attach-single root zpool attach -- probe-big "$(vdev probe-big 13)" "${disk[14]}"
    settle_scan probe-big || true
    state attach-single-state probe-big
    a=$(vdev probe-big 13)
    b=$(vdev probe-big 14)
    probe detach-to-single root zpool detach -- probe-big "$a"
    probe detach-stale-guid root zpool offline -- probe-big "$b"
    # The last member takes over the GUID of the mirror that disappears.
    state detach-to-single-state probe-big
    b=$(vdev probe-big 14)
    probe detach-only root zpool detach -- probe-big "$b"
    probe offline-only root zpool offline -- probe-big "$b"
    probe attach-4k root zpool attach -- probe-big "$b" "${disk[16]}"
    zpool destroy probe-big

    # RAIDZ: offline up to parity, and an expansion held at a byte limit.
    zpool destroy probe-m
    clean
    zpool create -m /srv/probe/probe-z probe-z raidz1 "${disk[1]}" "${disk[2]}" "${disk[3]}"
    fill probe-z 600
    a=$(vdev probe-z 1)
    b=$(vdev probe-z 2)
    probe raidz-detach root zpool detach -- probe-z "$a"
    probe raidz-offline root zpool offline -- probe-z "$a"
    probe raidz-offline-last root zpool offline -- probe-z "$b"
    probe expand-degraded root zpool attach -- probe-z raidz1-0 "${disk[4]}"
    probe raidz-online root zpool online -- probe-z "$a"
    settle_scan probe-z || true
    probe expand-4k root zpool attach -- probe-z raidz1-0 "${disk[16]}"
    probe expand-4k-left root wipefs -n -J "${disk[16]}"
    state expand-before probe-z
    probe expand-space-before alice zfs list -Hp -o used,available probe-z
    echo $((100 << 20)) >/sys/module/zfs/parameters/raidz_expand_max_reflow_bytes
    probe expand root zpool attach -- probe-z raidz1-0 "${disk[4]}"
    sleep 5
    state expand-running probe-z
    probe expand-running-text alice zpool status probe-z
    probe expand-second root zpool attach -- probe-z raidz1-0 "${disk[5]}"
    probe expand-replace root zpool replace -- probe-z "$b" "${disk[6]}"
    probe expand-offline root zpool offline -- probe-z "$b"
    probe expand-offline-back root zpool online -- probe-z "$b"
    probe expand-detach-new root zpool detach -- probe-z "$(vdev probe-z 4)"
    probe expand-scrub root zpool scrub -- probe-z
    probe expand-export root zpool export -- probe-z
    probe expand-import root zpool import -d /dev/disk/by-id -- probe-z
    state expand-reimported probe-z
    echo 0 >/sys/module/zfs/parameters/raidz_expand_max_reflow_bytes
    timeout 100 zpool wait -t raidz_expand probe-z || true
    state expand-done probe-z
    timeout 60 zpool wait -t scrub probe-z || true
    state expand-scrubbed probe-z
    probe expand-space-after alice zfs list -Hp -o used,available probe-z
    probe expand-size alice zpool list -Hpv probe-z
    probe history root zpool history -i probe-z
}

# Leave work running for a reset from the hypervisor; the options hold it after the boot too.
hold-resilver() {
    echo 'options zfs zfs_scan_suspend_progress=1' >/etc/modprobe.d/zino-probe.conf
    sync
    zpool create -m /srv/probe/probe-hold probe-hold "${disk[1]}"
    fill probe-hold 1500
    zpool attach probe-hold "${disk[1]}" "${disk[2]}"
    zinject -d "${disk[2]}-part1" -D 100:1 probe-hold >/dev/null
    sleep 12
    probe before alice zpool status -jpPt probe-hold
}
hold-expand() {
    echo 'options zfs raidz_expand_max_reflow_bytes=1' >/etc/modprobe.d/zino-probe.conf
    sync
    zpool create -m /srv/probe/probe-hold probe-hold raidz1 "${disk[@]:1:3}"
    fill probe-hold 1000
    echo $((400 << 20)) >/sys/module/zfs/parameters/raidz_expand_max_reflow_bytes
    zpool attach probe-hold raidz1-0 "${disk[4]}"
    sleep 12
    probe before alice zpool status -jpPt probe-hold
    probe before-text alice zpool status probe-hold
}

# What an unprivileged reader sees now, without changing anything.
state() {
    probe boot alice cat /proc/sys/kernel/random/boot_id
    probe status alice zpool status -jpPt
    probe text alice zpool status
    probe lsblk alice lsblk -J -b -o "$columns"
    probe by-id alice ls -l /dev/disk/by-id
    probe diskseq alice sh -c 'grep . /sys/block/sd*/diskseq'
    probe udev alice sh -c 'ls -d /sys/block/sd* | xargs -n 1 udevadm info -q property -p | grep -E "^(DEVNAME|DISKSEQ|ID_SERIAL|ID_SERIAL_SHORT|ID_SCSI_SERIAL|ID_WWN|ID_PATH)="'
    probe events root zpool events -H
}

sudo_() {
    # The stand-in prints its arguments and has no privileged effect.
    local bin=/usr/local/bin/zino-argv d=/dev/disk/by-id/scsi-0QEMU_QEMU_HARDDISK_drive-scsi1 rules=/etc/sudoers.d/zino-probe
    printf '%s\n' '#!/bin/sh' "printf '[%s]' \"\$@\"" >"$bin"
    chmod 0755 "$bin"
    rule() { # NAME ARGUMENTS: install one rule if it parses, and record the parser's answer.
        printf 'alice ALL=(root) NOPASSWD: %s %s\n' "$bin" "$2" >"$work/rule"
        chmod 0440 "$work/rule"
        probe "rule-$1" root sh -c "cat '$work/rule'; visudo -cf '$work/rule'"
        rm -f "$rules"
        ! visudo -cqf "$work/rule" &>/dev/null || install -m 0440 "$work/rule" "$rules"
    }
    try() {
        local name=$1
        shift
        probe "$name" alice sudo -n "$bin" "$@"
    }
    rule literal "helper --pool tank --disk $d"
    try literal-exact helper --pool tank --disk "$d"
    try literal-none
    try literal-helper helper
    try literal-no-disk helper --pool tank
    try literal-other-pool helper --pool tank2 --disk "$d"
    try literal-pool-prefix helper --pool tan --disk "$d"
    try literal-case helper --pool Tank --disk "$d"
    try literal-disk-suffix helper --pool tank --disk "${d}0"
    try literal-partition helper --pool tank --disk "$d-part1"
    try literal-device helper --pool tank --disk /dev/sdb
    try literal-dotdot helper --pool tank --disk "/dev/disk/by-id/../by-id/${d##*/}"
    try literal-double-slash helper --pool tank --disk "/dev/disk/by-id//${d##*/}"
    try literal-extra helper --pool tank --disk "$d" --disk "${d}0"
    try literal-reordered helper --disk "$d" --pool tank
    try literal-equals helper --pool=tank "--disk=$d"
    try literal-glob-given helper --pool 'tan?' --disk "$d"
    try literal-joined "helper --pool tank --disk $d"
    try literal-split helper '--pool tank' --disk "$d"
    try literal-empty helper --pool tank --disk "$d" ''
    try literal-newline helper --pool tank --disk "$d"$'\n'
    rule two "helper --pool tank --disk $d --disk ${d}2"
    try two-exact helper --pool tank --disk "$d" --disk "${d}2"
    try two-swapped helper --pool tank --disk "${d}2" --disk "$d"
    try two-one helper --pool tank --disk "$d"
    rule glob-disk "helper --pool tank --disk /dev/disk/by-id/scsi-*"
    try glob-one helper --pool tank --disk "$d"
    try glob-other-disk helper --pool tank --disk "${d}5"
    try glob-extra-disk helper --pool tank --disk "$d" --disk /dev/sda
    try glob-extra-pool helper --pool tank --disk "$d" --pool other --datasets other
    try glob-dotdot helper --pool tank --disk /dev/disk/by-id/scsi-/../../../sda
    rule glob-middle "helper --pool * --disk $d"
    try glob-middle-pool helper --pool other --disk "$d"
    try glob-middle-extra helper --pool other --disk /dev/sda --disk "$d"
    rule question "helper --pool tank --disk ${d}?"
    try question-one helper --pool tank --disk "${d}2"
    try question-two helper --pool tank --disk "${d}12"
    rule regex "^helper --pool tank --disk /dev/disk/by-id/scsi-[A-Za-z0-9_-]+\$"
    try regex-one helper --pool tank --disk "$d"
    try regex-extra helper --pool tank --disk "$d" --disk /dev/sda
    rule any ''
    try any-pool helper --pool other --disk /dev/sda
    # Real by-id names contain characters with a meaning in sudoers.
    local usb=/dev/disk/by-id/usb-Vendor_Disk_0123-0:0
    rule colon "helper --pool tank --disk $usb"
    try colon-exact helper --pool tank --disk "$usb"
    rule colon-escaped "helper --pool tank --disk ${usb/:/\\:}"
    try colon-escaped-exact helper --pool tank --disk "$usb"
    rule equals-raw "helper --pool=tank --disk=$d"
    try equals-raw-exact helper --pool=tank "--disk=$d"
    rule equals-escaped "helper --pool\\=tank --disk\\=$d"
    try equals-escaped-exact helper --pool=tank "--disk=$d"
    rule space 'helper --pool "my tank"'
    try space-exact helper --pool 'my tank'
    try space-split helper --pool my tank
    rule space-escaped 'helper --pool my\ tank'
    try space-escaped-exact helper --pool 'my tank'
    try space-escaped-split helper --pool my tank
    # Two rules allow either command line, never their union.
    printf 'alice ALL=(root) NOPASSWD: %s helper --pool tank, %s helper --pool other\n' "$bin" "$bin" >"$rules"
    try list-first helper --pool tank
    try list-second helper --pool other
    try list-union helper --pool tank --pool other
    rm -f "$rules" "$bin"
}

smart() {
    local n
    probe version alice smartctl -j --version
    both scan smartctl --scan-open -j
    for n in 1 15 16; do
        both "health-$n" smartctl -j -H -A "${disk[n]}"
    done
    both info smartctl -j -i "${disk[1]}"
    probe standby root smartctl -j -n standby -H -A "${disk[1]}"
    probe missing root smartctl -j -H -A /dev/disk/by-id/scsi-missing
    probe partition root smartctl -j -H -A "$root_disk"1
}

for section; do
    [[ $section =~ ^(inventory|create|import|export|devices|sudo|smart|state|hold-(resilver|expand)|hang-(swap|mounted|opened))$ ]] || die "unknown section $section"
done
for section; do
    echo "Section: $section" >&2
    : >probes
    [[ $section == state ]] || clean
    case $section in
    export) export_ ;;
    sudo) sudo_ ;;
    hang-*) hang "${section#hang-}" ;;
    *) "$section" ;;
    esac
    jq -n --arg section "$section" --arg os "$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release | tr -d '"')" --arg kernel "$(uname -r)" \
        --arg zfs "$(zfs version | tr '\n' ' ')" --arg util "$(lsblk --version)" --arg sudo "$(sudo -V | head -1)" \
        --slurpfile probes probes \
        '{section: $section, os: $os, kernel: $kernel, zfs: $zfs, util_linux: $util, sudo: $sudo, probes: $probes}' \
        >"$results/$section.json"
    case $section in
    state) exit 0 ;;
    hang-* | hold-*)
        echo 'Now reset the guest from the hypervisor.' >&2
        exit 0
        ;;
    esac
done
clean
rm -rf "$work"
