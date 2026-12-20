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
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux jq sudo
modprobe zfs
udevadm settle
useradd --create-home --shell /bin/bash alice
# Test sudo's argument matching without granting any privileged storage command.
printf 'alice ALL=(root) NOPASSWD: /usr/bin/echo helper --datasets tank/media\n' >/etc/sudoers.d/zfsui-lab
chmod 0440 /etc/sudoers.d/zfsui-lab
visudo -cq
cd "$(mktemp -d)"
probe() {
    local name=$1 user=$2 rc=0
    shift 2
    local run=(env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin)
    if [[ $user == alice ]]; then
        run=(setpriv --reuid=alice --regid=alice --init-groups "${run[@]}")
    fi
    echo "Probe: $name as $user"
    timeout 30 "${run[@]}" "$@" </dev/null >out 2>err || rc=$?
    jq -nc --arg name "$name" --arg user "$user" --argjson rc "$rc" --rawfile out out --rawfile err err \
        --args '{name: $name, user: $user, argv: $ARGS.positional, exit: $rc, stdout: $out, stderr: $err}' -- "$@" >>probes
}
probe sudo-exact alice sudo -n /usr/bin/echo helper --datasets tank/media
probe sudo-parent alice sudo -n /usr/bin/echo helper --datasets tank
probe sudo-sibling alice sudo -n /usr/bin/echo helper --datasets tank/media-old
probe sudo-child alice sudo -n /usr/bin/echo helper --datasets tank/media/photos
probe sudo-extra alice sudo -n /usr/bin/echo helper --datasets tank/media --datasets other
probe sudo-plain alice sudo -n /usr/bin/echo helper

zpool create -m none tank /dev/vdb
zpool create -m none -o compatibility=legacy other /dev/vdc
zfs set compression=lz4 tank
zfs create -o mountpoint=/mnt/media tank/media
zfs create tank/media/photos
zfs create -o compression=off tank/media/local
zfs create tank/media/local/child
zfs create -s -V 32M tank/media/volume
zfs create tank/media-old
# The key stays in guest RAM, outside the probed properties.
key=$(mktemp /run/zfsui-key.XXXXXXXX)
head -c 32 /dev/urandom >"$key"
zfs create -u -o encryption=on -o keyformat=raw -o keylocation="file://$key" tank/locked
rm -- "$key"
zfs unload-key tank/locked
zpool sync

zfs=/usr/sbin/zfs
props=(get -jp -t 'filesystem,volume' 'guid,compression,atime,recordsize,quota,reservation')
snaps=(list -jp -t snapshot -o 'name,guid,creation')
for user in alice root; do
    probe "properties-$user" "$user" "$zfs" "${props[@]}"
    probe "empty-$user" "$user" "$zfs" "${snaps[@]}" -r -- tank/media
    probe "max-record-$user" "$user" /usr/bin/cat /sys/module/zfs/parameters/zfs_max_recordsize
done
probe features alice /usr/sbin/zpool get -jp guid,readonly,feature@lz4_compress,feature@zstd_compress,feature@large_blocks tank other
probe locked-status alice "$zfs" get -jp guid,keystatus tank/locked
probe snapshot-alice alice "$zfs" snapshot -- tank/media@denied
probe set-alice alice "$zfs" set -- compression=off tank/media
probe inherit-alice alice "$zfs" inherit -- compression tank/media/local

# Check that a collision on the last child does not leave any earlier snapshot.
probe single root "$zfs" snapshot -- tank/media/photos@taken
probe collision root "$zfs" snapshot -- tank/media@taken tank/media/volume@taken tank/media/photos@taken
probe after-collision alice "$zfs" "${snaps[@]}" -r -- tank/media
probe tree root "$zfs" snapshot -- tank/media@daily tank/media/local@daily tank/media/local/child@daily \
    tank/media/photos@daily tank/media/volume@daily
probe volume root "$zfs" snapshot -- tank/media/volume@alone
probe locked root "$zfs" snapshot -- tank/locked@daily
probe locked-after alice "$zfs" get -jp guid,keystatus tank/locked
for user in alice root; do
    probe "tree-$user" "$user" "$zfs" "${snaps[@]}" -r -- tank/media
done
probe depth-one alice "$zfs" "${snaps[@]}" -d 1 -- tank/media
probe volume-list alice "$zfs" "${snaps[@]}" -d 1 -- tank/media/volume
probe missing alice "$zfs" "${snaps[@]}" -r -- tank/missing

probe set-compression root "$zfs" set -- compression=zstd tank/media
probe set-atime root "$zfs" set -- atime=off tank/media
probe set-recordsize root "$zfs" set -- recordsize=1048576 tank/media
probe set-quota root "$zfs" set -- quota=134217728 tank/media
probe set-reservation root "$zfs" set -- reservation=16777216 tank/media
probe volume-compression root "$zfs" set -- compression=lz4 tank/media/volume
probe volume-reservation root "$zfs" set -- reservation=8388608 tank/media/volume
probe overrides alice "$zfs" "${props[@]}"
probe mount-options alice /usr/bin/findmnt -no OPTIONS /mnt/media
probe volume-atime root "$zfs" set -- atime=off tank/media/volume
probe volume-recordsize root "$zfs" set -- recordsize=4096 tank/media/volume
probe volume-quota root "$zfs" set -- quota=16777216 tank/media/volume
probe invalid-recordsize root "$zfs" set -- recordsize=12345 tank/media
probe impossible-reservation root "$zfs" set -- reservation=2147483648 tank/media
probe legacy-compression root "$zfs" set -- compression=zstd other
probe legacy-recordsize root "$zfs" set -- recordsize=1048576 other
for prop in compression atime recordsize quota reservation; do
    probe "inherit-$prop" root "$zfs" inherit -- "$prop" tank/media
done
probe clear-quota root "$zfs" set -- quota=none tank/media
probe clear-reservation root "$zfs" set -- reservation=none tank/media
probe volume-clear root "$zfs" set -- reservation=none tank/media/volume
probe volume-inherit root "$zfs" inherit -- compression tank/media/volume
probe restored alice "$zfs" "${props[@]}"
probe rename root "$zfs" rename tank/media/photos tank/media/renamed
probe replace root "$zfs" create tank/media/photos
probe identities alice "$zfs" get -jp guid tank/media/photos tank/media/renamed
chmod 0600 /dev/zfs
probe denied alice "$zfs" "${snaps[@]}" -r -- tank/media

jq -n --arg kernel "$(uname -r)" --arg zfs "$(zfs version | tr '\n' ' ')" --arg sudo "$(sudo -V | head -1)" \
    --slurpfile probes probes '{kernel: $kernel, zfs: $zfs, sudo: $sudo, probes: $probes}' \
    >/dev/virtio-ports/org.zfsui.report
