#!/bin/bash
set -euo pipefail

# Never touch storage or accounts outside the disposable guest.
[[ $(< /sys/class/dmi/id/product_serial) == zfsui-lab ]]
ports=/dev/virtio-ports/org.zfsui
[[ -c $ports.progress && -c $ports.report && -c $ports.ready && -c $ports.control ]]
trap 'systemctl --no-block poweroff' EXIT
exec >"$ports.progress" 2>&1
trap 'echo "Guest setup failed at line $LINENO"' ERR
[[ $(< /sys/block/vdb/serial) == zfsui-pool ]]
[[ $(< /sys/block/vdc/serial) == zfsui-mirror1 ]]
[[ $(< /sys/block/vdd/serial) == zfsui-mirror2 ]]
export DEBIAN_FRONTEND=noninteractive LC_ALL=C

mkdir -p /mnt/seed /opt/zfsui
mount -o ro /dev/disk/by-label/cidata /mnt/seed
printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux \
    jq socat cargo-web rustc-web libpam0g-dev
modprobe zfs
udevadm settle

# The harness, not zfsui, prepares storage and the operator account.
zpool create -m none tank /dev/vdb
zpool sync tank
useradd --create-home --shell /bin/bash alice
printf 'alice:%s\n' "$(< /mnt/seed/password)" | chpasswd

tar -C /opt/zfsui -xf /mnt/seed/src.tar
(cd /opt/zfsui && cargo build --offline --locked --release --bin zfsui)
install -m 0755 /opt/zfsui/target/release/zfsui /usr/local/bin/zfsui

# All pools, so export and creation by the harness stay comparable.
state() {
    zpool history 2>&1 || true
    zpool get -H -o name,property,value,source all 2>&1 |
        grep -Ev '\s(allocated|free|capacity|fragmentation|freeing|leaked|load_guid|expandsize)\s' || true
    zfs get -H -o name,property,value,source -s local,received all 2>&1 || true
}
# Only zfsui runs between two harness steps, so nothing may change in between.
snapshot() {
    state >expected
    touch /run/marker
}
verify() {
    state >now
    diff expected now >>drift || true
    find /etc /home/alice /usr/local -newer /run/marker -print >>changed
}
# Root readings with zfsui's own arguments, for an independent comparison.
reading() {
    local dir
    dir=$(mktemp -d)
    zpool list -jp -o name,guid,health,size,allocated,free >"$dir/list"
    zpool status -j >"$dir/status"
    zfs list -jp -t filesystem,volume -o name,guid,type,used,available,referenced,mounted,mountpoint,volsize \
        >"$dir/datasets" 2>/dev/null
    zfs get -jp -t filesystem,volume guid,compression,quota,encryption,keystatus >"$dir/properties"
    jq -nc --arg step "$1" --rawfile list "$dir/list" --rawfile status "$dir/status" \
        --rawfile datasets "$dir/datasets" --rawfile properties "$dir/properties" \
        'def doc: if . == "" then null else fromjson end;
        {step: $step, list: ($list | doc), status: ($status | doc),
         datasets: ($datasets | doc), properties: ($properties | doc)}'
}
: >drift
: >changed
snapshot

# setpriv execs zfsui, so the PID below is the server itself and receives SIGTERM.
setpriv --reuid=alice --regid=alice --init-groups /usr/local/bin/zfsui serve --read-only --port 18080 >/run/zfsui.log 2>&1 &
server=$!
for _ in {1..50}; do
    ss -ltnH 'sport = :18080' | grep -q 127.0.0.1 && break
    sleep 0.2
done
ss -ltnH 'sport = :18080' | grep -q 127.0.0.1
# Stand-in for an SSH tunnel: QEMU forwards host loopback to this port only.
socat TCP-LISTEN:18081,reuseaddr,fork TCP:127.0.0.1:18080 &
forwarder=$!

# Independent reading as root for the browser comparison.
zpool list -jp -o name,guid,health,size,allocated,free >"$ports.ready"
echo "READY: waiting for the host"

# Fixed harness steps named by Playwright; anything else ends the run.
steps=()
exec 3<>"$ports.control"
while IFS= read -r step <&3; do
    verify
    echo "Harness step: $step"
    case $step in
        inventory)
            zfs set compression=lz4 tank
            zfs create -o mountpoint=/mnt/media -o quota=128M tank/media
            zfs create -u tank/media/photos
            zfs create -V 32M tank/volume
            zpool create -o compatibility=legacy -m none archive mirror /dev/vdc /dev/vdd
            zpool offline -f archive /dev/vdd
            ;;
        change) zfs set compression=zstd tank/media ;;
        remove) zfs destroy tank/media/photos ;;
        deny) chmod 0600 /dev/zfs ;;
        allow) chmod 0666 /dev/zfs ;;
        empty) zpool export -a ;;
        *) break ;;
    esac
    steps+=("$step")
    zpool sync 2>/dev/null || true
    udevadm settle
    snapshot
    reading "$step" >&3
done

kill "$forwarder"
running=false
kill -0 "$server" 2>/dev/null && running=true
kill -TERM "$server"
exit_code=0
wait "$server" || exit_code=$?
verify
changed=$(jq -R . changed | jq -s .)
password_logged=false
grep -qF -- "$(< /mnt/seed/password)" /run/zfsui.log && password_logged=true
jq -n --argjson running "$running" --argjson exit "$exit_code" --argjson changed "$changed" \
    --argjson password_logged "$password_logged" --rawfile log /run/zfsui.log \
    --rawfile drift drift --arg rustc "$(rustc --version)" --args \
    '{rustc: $rustc, running_until_stop: $running, exit_after_sigterm: $exit,
      storage_unchanged: ($drift == ""), drift: $drift, steps: $ARGS.positional,
      changed_files: $changed, password_logged: $password_logged, server_log: $log}' -- "${steps[@]}" \
    >"$ports.report"
