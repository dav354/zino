#!/bin/bash
set -euo pipefail

# Never touch storage or accounts outside the disposable guest.
[[ $(< /sys/class/dmi/id/product_serial) == zfsui-lab ]]
[[ -c /dev/virtio-ports/org.zfsui.progress && -c /dev/virtio-ports/org.zfsui.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zfsui.progress 2>&1
trap 'echo "Guest setup failed at line $LINENO"' ERR
[[ $(< /sys/block/vdb/serial) == zfsui-pool ]]
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux jq python3
modprobe zfs
udevadm settle
useradd --create-home --shell /bin/bash alice
cd "$(mktemp -d)"
probe() {
    local name=$1 user=$2 rc=0
    shift 2
    local run=(env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin)
    if [[ $user == alice ]]; then
        run=(setpriv --reuid=alice --regid=alice --init-groups "${run[@]}")
    fi
    echo "Probe: $name as $user"
    timeout 60 "${run[@]}" "$@" <"${stdin:-/dev/null}" >out 2>err || rc=$?
    jq -nc --arg name "$name" --arg user "$user" --argjson rc "$rc" --rawfile out out --rawfile err err \
        --args '{name: $name, user: $user, argv: $ARGS.positional, exit: $rc, stdout: $out, stderr: $err}' -- "$@" >>probes
}
# Feeds a probe's standard input from a file in guest RAM.
with_input() {
    local file
    file=$(mktemp /run/zfsui-input.XXXXXXXX)
    printf '%s' "$1" >"$file"
    shift
    stdin=$file "$@"
    rm -- "$file"
}
zfs=/usr/sbin/zfs

zpool create -m none tank /dev/vdb
zfs create -o mountpoint=/mnt/media tank/media
zfs create tank/media/docs
printf 'first version\n' >/mnt/media/docs/report.txt
printf 'secret\n' >/mnt/media/docs/private.txt
chmod 0600 /mnt/media/docs/private.txt
zfs snapshot tank/media/docs@a
printf 'second version\n' >/mnt/media/docs/report.txt
printf 'spaced\n' >'/mnt/media/docs/with space.txt'
printf 'newline\n' >$'/mnt/media/docs/with\nnewline.txt'
mv /mnt/media/docs/private.txt /mnt/media/docs/renamed.txt
mkdir /mnt/media/docs/many
for i in $(seq 1 3000); do : >"/mnt/media/docs/many/f$i"; done
ln -s /etc/passwd /mnt/media/docs/link
truncate -s 64M /mnt/media/docs/sparse.bin
zfs snapshot tank/media/docs@b
rm /mnt/media/docs/report.txt
zfs create tank/media/old
zfs snapshot tank/media/old@one
zfs snapshot tank/media/old@two
zfs create -o compression=off tank/media/a
zfs create -o compression=zstd tank/media/a/b
zfs snapshot -r tank/media@old
zpool sync

# Readings the explorer would need without the helper.
deps=(get -jp -t all 'origin,clones,usedbysnapshots,encryptionroot,keystatus,keylocation,keyformat')
for user in alice root; do
    probe "deps-$user" "$user" "$zfs" "${deps[@]}" -r -- tank/media
    probe "dry-leaf-$user" "$user" "$zfs" destroy -nvp -r -- tank/media/old
    probe "dry-snap-$user" "$user" "$zfs" destroy -nvp -r -- tank/media@old
    probe "dry-one-$user" "$user" "$zfs" destroy -nvp -- tank/media/old@two
    probe "diff-$user" "$user" "$zfs" diff -H -- tank/media/docs@a tank/media/docs@b
    probe "diff-live-$user" "$user" "$zfs" diff -H -- tank/media/docs@b
    probe "private-$user" "$user" /usr/bin/cat /mnt/media/docs/.zfs/snapshot/a/private.txt
done
probe diff-size root /bin/sh -c "$zfs diff -H -- tank/media/docs@a tank/media/docs@b | wc -lc"

# File access with openat2: snapshot automounts, symlinks, mount crossings, existing targets.
cat >/run/openat2.py <<'PY'
import ctypes, errno, json, os, sys
libc = ctypes.CDLL(None, use_errno=True)
class How(ctypes.Structure):
    _fields_ = [("flags", ctypes.c_uint64), ("mode", ctypes.c_uint64), ("resolve", ctypes.c_uint64)]
BENEATH, NO_SYMLINKS, NO_XDEV = 0x08, 0x04, 0x01
def openat2(fd, path, flags, resolve, mode=0):
    how = How(flags | os.O_CLOEXEC, mode, resolve)
    r = libc.syscall(437, fd, path.encode(), ctypes.byref(how), ctypes.sizeof(how))
    if r < 0:
        return None, errno.errorcode[ctypes.get_errno()]
    return r, None
def mount(fd):
    with open(f"/proc/self/fdinfo/{fd}") as info:
        mount_id = next(line.split()[1] for line in info if line.startswith("mnt_id:"))
    with open("/proc/self/mountinfo") as mounts:
        for line in mounts:
            if line.split()[0] == mount_id:
                left, right = line.split(" - ", 1)
                return {"at": left.split()[4], "type": right.split()[0], "source": right.split()[1]}
    return None
all3 = BENEATH | NO_SYMLINKS | NO_XDEV
root = os.open("/mnt/media/docs", os.O_RDONLY | os.O_DIRECTORY)
out = {"dataset_mount": mount(root)}
_, out["direct_no_xdev"] = openat2(root, ".zfs/snapshot/b/report.txt", os.O_RDONLY, all3)
fd, out["direct_xdev_allowed"] = openat2(root, ".zfs/snapshot/b/report.txt", os.O_RDONLY, BENEATH | NO_SYMLINKS)
snap, out["snapshot_dir"] = openat2(root, ".zfs/snapshot/b", os.O_RDONLY | os.O_DIRECTORY, BENEATH | NO_SYMLINKS)
if snap is not None:
    out["snapshot_dev_differs"] = os.fstat(snap).st_dev != os.fstat(root).st_dev
    out["snapshot_mount"] = mount(snap)
    f, out["inside_snapshot"] = openat2(snap, "report.txt", os.O_RDONLY, all3)
    if f is not None:
        out["content"] = os.read(f, 100).decode()
    _, out["symlink"] = openat2(snap, "link", os.O_RDONLY, all3)
    _, out["dotdot"] = openat2(snap, "../a/report.txt", os.O_RDONLY, all3)
    _, out["submount"] = openat2(root, "sub/x", os.O_RDONLY, all3)
    st = os.fstat(openat2(snap, "sparse.bin", os.O_RDONLY, all3)[0])
    out["sparse"] = {"size": st.st_size, "blocks": st.st_blocks}
_, out["exists"] = openat2(root, "with space.txt", os.O_WRONLY | os.O_CREAT | os.O_EXCL, all3, 0o600)
new, out["create"] = openat2(root, "report.restored", os.O_WRONLY | os.O_CREAT | os.O_EXCL, all3, 0o600)
# Check early verification with no visible partial file and atomic publication.
try:
    tmp = os.open(".", os.O_TMPFILE | os.O_RDWR | os.O_CLOEXEC, 0o600, dir_fd=root)
except OSError as e:
    out["tmpfile"] = errno.errorcode[e.errno]
else:
    def publish(name):
        if libc.linkat(tmp, b"", root, name, 0x1000) != 0: # AT_EMPTY_PATH
            return errno.errorcode[ctypes.get_errno()]
        return None
    out["tmpfile"] = None
    os.write(tmp, b"probe only\n")
    os.fsync(tmp)
    out["publish_existing"] = publish(b"report.restored")
    out["publish_new"] = publish(b"report.verified")
    os.close(tmp)
    if out["publish_new"] is None:
        with open("/mnt/media/docs/report.verified", "rb") as copy:
            out["published_contents"] = copy.read().decode()
print(json.dumps(out))
PY
mkdir /mnt/media/docs/sub
mount -t tmpfs tmpfs /mnt/media/docs/sub
: >/mnt/media/docs/sub/x
probe openat2 root /usr/bin/python3 /run/openat2.py
umount /mnt/media/docs/sub

# Clones and holds block destroys and rollbacks.
probe clone root "$zfs" clone -- tank/media/docs@b tank/media/check
probe hold root "$zfs" hold -- keep tank/media/old@one
for user in alice root; do
    probe "holds-$user" "$user" "$zfs" holds -H -r -- tank/media/old@one
    probe "holds-json-$user" "$user" "$zfs" holds -j -- tank/media/old@one
    probe "clones-$user" "$user" "$zfs" get -jp origin,clones -- tank/media/check tank/media/docs@b
done
probe destroy-origin root "$zfs" destroy -- tank/media/docs@b
probe destroy-held root "$zfs" destroy -r -- tank/media/old
probe dry-held root "$zfs" destroy -nvp -r -- tank/media/old
probe release root "$zfs" release -- keep tank/media/old@one
probe destroy-parent root "$zfs" destroy -- tank/media/a
probe destroy-leaf root "$zfs" destroy -r -- tank/media/old
probe destroy-snaps root "$zfs" destroy -r -- tank/media@old

# Rollback: newer snapshots, clones and a busy mount.
probe rollback-older root "$zfs" rollback -- tank/media/docs@a
probe rollback-clone root "$zfs" rollback -r -- tank/media/docs@a
probe destroy-clone root "$zfs" destroy -- tank/media/check
(cd /mnt/media/docs && sleep 20) &
busy=$!
sleep 1
probe rollback-busy root "$zfs" rollback -r -- tank/media/docs@a
kill "$busy" || true
wait "$busy" || true
probe rollback-done root /bin/sh -c "cat /mnt/media/docs/report.txt; $zfs list -H -t snapshot -o name -r tank/media/docs"

# Bookmarks can outlive their snapshots, but not a rollback past them.
marks=(list -jp -t bookmark -o name,createtxg -d 1 -- tank/media/docs)
probe bookmarks-empty alice "$zfs" "${marks[@]}"
zfs bookmark tank/media/docs@a tank/media/docs#base
zfs snapshot tank/media/docs@later
zfs bookmark tank/media/docs@later tank/media/docs#send
zfs destroy -- tank/media/docs@later
for user in alice root; do
    probe "bookmarks-$user" "$user" "$zfs" "${marks[@]}"
    probe "marked-deps-$user" "$user" "$zfs" get -jp -t filesystem,volume,snapshot -d 1 guid,origin,clones,userrefs,usedbysnapshots,encryptionroot -- tank/media/docs
    probe "dry-marked-$user" "$user" "$zfs" destroy -nvp -r -- tank/media/docs
done
probe rollback-marked root "$zfs" rollback -- tank/media/docs@a
probe rollback-past-mark root "$zfs" rollback -r -- tank/media/docs@a
probe bookmarks-after alice "$zfs" "${marks[@]}"
probe destroy-marked root "$zfs" destroy -r -- tank/media/docs

# Destroying the last clone can also remove its deferred origin.
zfs create tank/media/deferred
zfs snapshot tank/media/deferred@send
zfs clone tank/media/deferred@send tank/media/last-clone
zfs destroy -d tank/media/deferred@send
snap_state=(list -jp -t snapshot -o guid,clones,userrefs,defer_destroy)
for user in alice root; do
    probe "deferred-$user" "$user" "$zfs" "${snap_state[@]}" -- tank/media/deferred@send
    probe "snap-state-$user" "$user" "$zfs" "${snap_state[@]}" -r -- tank/media
    probe "clone-origin-$user" "$user" "$zfs" get -jp guid,origin -- tank/media/last-clone
    probe "dry-clone-$user" "$user" "$zfs" destroy -nvp -r -- tank/media/last-clone
done
probe destroy-last-clone root "$zfs" destroy -r -- tank/media/last-clone
probe deferred-after alice "$zfs" "${snap_state[@]}" -d 1 -- tank/media/deferred

# Measure a real copy and separate read-back on the disposable ZFS disk.
zfs create tank/media/timing
head -c 64M /dev/urandom >/mnt/media/timing/sample
zfs snapshot tank/media/timing@source
cat >/run/restore-timing.py <<'PY'
import json, os, shutil, time
source = "/mnt/media/timing/.zfs/snapshot/source/sample"
target = "/mnt/media/timing/copy"
started = time.monotonic()
with open(source, "rb") as old, open(target, "xb") as new:
    shutil.copyfileobj(old, new, length=1 << 20)
    new.flush()
    os.fsync(new.fileno())
copied = time.monotonic()
with open(source, "rb") as old, open(target, "rb") as new:
    while True:
        left, right = old.read(1 << 20), new.read(1 << 20)
        if left != right:
            raise RuntimeError("read-back mismatch")
        if not left:
            break
verified = time.monotonic()
print(json.dumps({"bytes": os.stat(target).st_size, "copy_ms": round(1000 * (copied - started)), "verify_ms": round(1000 * (verified - copied))}))
PY
probe restore-timing root /usr/bin/python3 /run/restore-timing.py

# Creation and recursive inheritance.
probe create-fs root "$zfs" create -o recordsize=1M -o atime=off -- tank/media/films
probe create-vol root "$zfs" create -V 16M -b 16K -- tank/media/vm
probe create-taken root "$zfs" create -- tank/media/films
probe create-below-volume root "$zfs" create -- tank/media/vm/x
probe create-props alice "$zfs" get -jp recordsize,atime,compression,volsize,volblocksize -- tank/media/films tank/media/vm
probe inherit-r root "$zfs" inherit -r -- compression tank/media
probe inherit-after alice "$zfs" get -jp -r compression -- tank/media

# Encryption with passphrases on standard input; the passphrase must not leak.
pass='zfsui-lab-passphrase'
with_input "$pass" probe enc-short root "$zfs" create -o encryption=on -o keyformat=passphrase -o keylocation=prompt -- tank/media/short
with_input "short" probe enc-tooshort root "$zfs" create -o encryption=on -o keyformat=passphrase -o keylocation=prompt -- tank/media/tiny
with_input "$pass"$'\n'"$pass"$'\n' probe enc-create root "$zfs" create -o encryption=on -o keyformat=passphrase -o keylocation=prompt -- tank/media/private
probe enc-state alice "$zfs" get -jp encryptionroot,keystatus,keylocation,keyformat,mounted -- tank/media/private
probe unload-mounted root "$zfs" unload-key -- tank/media/private
probe unmount root "$zfs" unmount -- tank/media/private
probe unload root "$zfs" unload-key -- tank/media/private
with_input "wrong-passphrase" probe load-wrong root "$zfs" load-key -- tank/media/private
with_input "$pass" probe load-right root "$zfs" load-key -- tank/media/private
probe mount root "$zfs" mount -- tank/media/private
with_input "${pass}2"$'\n'"${pass}2"$'\n' probe change-key root "$zfs" change-key -o keyformat=passphrase -o keylocation=prompt -- tank/media/private
mkdir -m 0700 /root/keys
printf '%s' "$pass" >/root/keys/media
chmod 0600 /root/keys/media
probe enc-file root "$zfs" create -o encryption=on -o keyformat=passphrase -o keylocation=file:///root/keys/media -- tank/media/keyed
probe keyed-unload root /bin/sh -c "$zfs unmount tank/media/keyed && $zfs unload-key tank/media/keyed"
probe keyed-load root "$zfs" load-key -- tank/media/keyed
leaked=false
if zpool history -il | grep -qF -- "$pass" || journalctl --no-pager | grep -qF -- "$pass"; then
    leaked=true
fi

jq -n --arg kernel "$(uname -r)" --arg zfs "$(zfs version | tr '\n' ' ')" --argjson leaked "$leaked" \
    --slurpfile probes probes '{kernel: $kernel, zfs: $zfs, passphrase_leaked: $leaked, probes: $probes}' \
    >/dev/virtio-ports/org.zfsui.report
