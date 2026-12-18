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

state() {
    zpool history tank
    zpool get -H -o name,property,value,source all tank | grep -Ev '\s(allocated|free|capacity|fragmentation|freeing|leaked|load_guid)\s'
    zfs get -H -o name,property,value,source -s local,received all
}
state >before
touch /run/marker
sleep 1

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
read -r _ <"$ports.control"

kill "$forwarder"
running=false
kill -0 "$server" 2>/dev/null && running=true
kill -TERM "$server"
exit_code=0
wait "$server" || exit_code=$?
state >after

changed=$(find /etc /home/alice /usr/local -newer /run/marker -print | jq -R . | jq -s .)
password_logged=false
grep -qF -- "$(< /mnt/seed/password)" /run/zfsui.log && password_logged=true
jq -n --argjson running "$running" --argjson exit "$exit_code" --argjson changed "$changed" \
    --argjson password_logged "$password_logged" --rawfile log /run/zfsui.log \
    --rawfile before before --rawfile after after --arg rustc "$(rustc --version)" \
    '{rustc: $rustc, running_until_stop: $running, exit_after_sigterm: $exit,
      storage_unchanged: ($before == $after), state_before: $before, state_after: $after,
      changed_files: $changed, password_logged: $password_logged, server_log: $log}' \
    >"$ports.report"
