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
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux jq sudo python3
modprobe zfs
udevadm settle
# alice is the operator with sudo rights; bob is another local account.
useradd --create-home --shell /bin/bash alice
useradd --create-home --shell /bin/bash bob
# alice may run anything; bob only one fixed command, as a narrow helper rule would allow.
printf 'alice ALL=(root) NOPASSWD: ALL\nbob ALL=(root) NOPASSWD: /usr/bin/env\n' >/etc/sudoers.d/zfsui-lab
chmod 0440 /etc/sudoers.d/zfsui-lab
visudo -cq

cd "$(mktemp -d)"
# The probes run as alice and bob, who must read the helper scripts here.
chmod 0755 .
as() {
    local user=$1
    shift
    if [[ $user == root ]]; then
        env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin "$@"
    else
        setpriv --reuid="$user" --regid="$user" --init-groups env -i LC_ALL=C \
            PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME="/home/$user" "$@"
    fi
}
export -f as
# probe NAME USER ARGV...: exit code and both streams. A hang ends after 30 s with 124.
probe() {
    local name=$1 user=$2 rc=0
    shift 2
    echo "Probe: $name as $user" >&2
    timeout 30 bash -c 'as "$@"' _ "$user" "$@" </dev/null >out 2>err || rc=$?
    jq -nc --arg name "$name" --arg user "$user" --argjson rc "$rc" --rawfile stdout out --rawfile stderr err \
        --args '{name: $name, user: $user, argv: $ARGS.positional, exit: $rc, stdout: $stdout, stderr: $stderr}' -- "$@"
}
state() { zpool status -jpt tank | jq -c '.pools.tank | {scan: .scan_stats, trim: [.. | objects | select(has("trim_state")) | {name, trim_state}]}'; }

echo 'Packages installed; probing sudo'
# 1. What sudo passes on, and whether the caller can inject environment.
{
    probe sudo-env alice sudo /usr/bin/env
    probe sudo-inject alice sudo ZFSUI_EVIL=1 /usr/bin/env
    probe sudo-preserve alice sudo --preserve-env=PATH /usr/bin/env
    probe sudo-forge alice sudo SUDO_UID=1002 SUDO_USER=bob /usr/bin/env
    probe sudo-narrow bob sudo -n /usr/bin/env
    probe sudo-narrow-inject bob sudo -n ZFSUI_EVIL=1 /usr/bin/env
    probe sudo-narrow-forge bob sudo -n SUDO_UID=1001 /usr/bin/env
    probe sudo-narrow-other bob sudo -n /usr/bin/id
    probe sudo-uid alice sudo /usr/bin/id -u
} >sudo.jsonl

# 2. A root process owning a socket for alice: permissions and SO_PEERCRED.
cat >server.py <<'PY'
import os, socket, struct, sys
alice = int(sys.argv[1])
os.makedirs("/run/zfsui", mode=0o755, exist_ok=True)
path = f"/run/zfsui/{alice}.sock"
if os.path.exists(path):
    os.unlink(path)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
old = os.umask(0o177)
srv.bind(path)
os.umask(old)
os.chown(path, alice, -1)
os.chmod(path, 0o600)
srv.listen(4)
srv.settimeout(20)  # a probe that never connects must not stall the run
print(oct(os.stat(path).st_mode & 0o777), os.stat(path).st_uid, flush=True)
for _ in range(int(sys.argv[2])):
    try:
        conn, _ = srv.accept()
    except socket.timeout:
        print("timed out waiting for a peer", flush=True)
        break
    pid, uid, gid = struct.unpack("3i", conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    conn.sendall(b"accepted\n" if uid == alice else b"refused\n")
    print(f"peer uid={uid}", flush=True)
    conn.close()
os.unlink(path)
PY
cat >client.py <<'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
try:
    s.connect(sys.argv[1])
except OSError as e:
    print(f"connect failed: {e.strerror}")
    sys.exit(1)
print(s.recv(64).decode().strip())
PY
alice=$(id -u alice)
sock=/run/zfsui/$alice.sock
python3 server.py "$alice" 2 >server.out &
server=$!
for _ in {1..50}; do [[ -S $sock ]] && break; sleep 0.1; done
{
    probe socket-stat root /usr/bin/stat -c '%a %U %G' /run/zfsui "$sock"
    probe connect-alice alice /usr/bin/python3 client.py "$sock"
    probe connect-bob bob /usr/bin/python3 client.py "$sock"
    # The socket still exists here; alice must not be able to remove or replace it.
    probe replace-alice alice /usr/bin/rm "$sock"
    probe connect-root root /usr/bin/python3 client.py "$sock"
} >socket.jsonl
wait "$server"
probe socket-gone root /usr/bin/test ! -e "$sock" >>socket.jsonl
cp server.out server.log

echo 'Probing zpool privileges'
# 3. Which scrub and TRIM commands need root, and their native state.
zpool create -m none tank /dev/vdb
zfs create -o mountpoint=/mnt/data tank/data
head -c 384M /dev/urandom >/mnt/data/fill
zpool sync tank
: >zpool.jsonl
# Read the state only after the command has returned.
step() {
    local name=$1 user=$2 result
    shift 2
    result=$(probe "$name" "$user" "$@")
    jq -c --argjson state "$(state)" '. + {after: $state}' <<<"$result" >>zpool.jsonl
}
step scrub-alice alice /usr/sbin/zpool scrub tank
step scrub-stop-idle root /usr/sbin/zpool scrub -s tank
step scrub-start root /usr/sbin/zpool scrub -- tank
step scrub-again root /usr/sbin/zpool scrub tank
step scrub-pause root /usr/sbin/zpool scrub -p tank
step scrub-pause-again root /usr/sbin/zpool scrub -p tank
step scrub-resume root /usr/sbin/zpool scrub tank
step scrub-stop root /usr/sbin/zpool scrub -s tank
step option-pool root /usr/sbin/zpool scrub -- -h
step trim-alice alice /usr/sbin/zpool trim tank
step trim-start root /usr/sbin/zpool trim -r 16M -- tank
step trim-suspend root /usr/sbin/zpool trim -s tank
step trim-resume root /usr/sbin/zpool trim -r 16M tank
step trim-cancel root /usr/sbin/zpool trim -c tank
step trim-cancel-idle root /usr/sbin/zpool trim -c tank
step status-alice alice /usr/sbin/zpool status -jpt tank

jq -n --arg kernel "$(uname -r)" --arg zfs "$(zfs version | tr '\n' ' ')" --arg sudo_version "$(sudo -V | head -1)" \
    --argjson alice "$alice" --rawfile server server.log \
    --slurpfile sudo sudo.jsonl --slurpfile socket socket.jsonl --slurpfile zpool zpool.jsonl \
    '{kernel: $kernel, zfs: $zfs, sudo_version: $sudo_version, alice: $alice, server: $server,
      sudo: $sudo, socket: $socket, zpool: $zpool}' >/dev/virtio-ports/org.zfsui.report
