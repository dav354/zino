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
# An automatic upgrade during the run would change files under /etc.
systemctl mask --now apt-daily.timer apt-daily-upgrade.timer

mkdir -p /mnt/seed /opt/zfsui
mount -o ro /dev/disk/by-label/cidata /mnt/seed
printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux \
    zfs-zed jq socat strace openssh-client openssh-server cargo-web rustc-web libpam0g-dev sudo dmsetup
# Keep little scrub I/O in flight so pause does not drain the test pool.
modprobe zfs zfs_scan_vdev_limit=1048576 zfs_vdev_scrub_max_active=1
# ZED skips its start condition while the module is missing during installation.
systemctl restart zfs-zed.service
udevadm settle

# The harness, not zfsui, prepares storage and the operator account.
# Slow small discards so an unthrottled TRIM lasts through browser actions.
dmsetup create zfsui-tank --table "0 $(blockdev --getsz /dev/vdb) delay /dev/vdb 0 0 /dev/vdb 0 10"
echo 131072 >/sys/module/zfs/parameters/zfs_trim_extent_bytes_max
echo 1 >/sys/module/zfs/parameters/zfs_trim_queue_limit
zpool create -m none tank /dev/mapper/zfsui-tank
zpool sync tank
useradd --create-home --shell /bin/bash alice
printf 'alice:%s\n' "$(< /mnt/seed/password)" | chpasswd
# alice may start the write helper and nothing else as root; bob is a bystander.
useradd --create-home --shell /bin/bash bob
printf 'alice ALL=(root) NOPASSWD: /usr/local/bin/zfsui helper, /usr/local/bin/zfsui helper --read-only, /usr/local/bin/zfsui helper --datasets tank/media\n' \
    >/etc/sudoers.d/zfsui-helper
chmod 0440 /etc/sudoers.d/zfsui-helper
visudo -cq
# Says hello on the helper socket and prints the answer, or why it could not connect.
mkdir -p /usr/local/lib/zfsui-lab
cat >/usr/local/lib/zfsui-lab/peer.py <<'PY2'
import os, socket, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(5)
try:
    s.connect(sys.argv[1])
except OSError as e:
    print(f"connect failed: {e.strerror}")
    sys.exit(1)
if os.getuid() != 0:
    s.sendall(b'{"version":1,"op":"hello"}\n')
print(s.recv(4096).decode().strip())
PY2
# Runs a command on its own terminal. SIGUSR1 types Ctrl-C; killing this script closes the terminal.
cat >/usr/local/lib/zfsui-lab/terminal.py <<'PY3'
import os, pty, signal, sys
pid, fd = pty.fork()
if pid == 0:
    # A background shell job ignores SIGINT; an operator's terminal does not.
    for s in (signal.SIGINT, signal.SIGQUIT, signal.SIGHUP, signal.SIGTERM):
        signal.signal(s, signal.SIG_DFL)
    os.execvp(sys.argv[1], sys.argv[1:])
signal.signal(signal.SIGUSR1, lambda *_: os.write(fd, b"\x03"))
while True:
    try:
        data = os.read(fd, 4096)
    except OSError:
        break
    if not data:
        break
    os.write(1, data)
os.waitpid(pid, 0)
PY3

tar -C /opt/zfsui -xf /mnt/seed/src.tar
(cd /opt/zfsui && cargo build --offline --locked --release --bin zfsui)
install -m 0755 /opt/zfsui/target/release/zfsui /usr/local/bin/zfsui

# Only the disposable guest can use this key, and only for one fixed command.
start_scrub() {
    local dir
    dir=$(mktemp -d /run/scrub.XXXXXXXX)
    ssh-keygen -q -t ed25519 -N '' -f "$dir/key"
    printf 'restrict,command="/usr/sbin/zpool scrub tank" %s\n' "$(<"$dir/key.pub")" >"$dir/authorized_keys"
    printf '[127.0.0.1]:2222 %s\n' "$(</etc/ssh/ssh_host_ed25519_key.pub)" >"$dir/known_hosts"
    /usr/sbin/sshd -f /dev/null -p 2222 -o ListenAddress=127.0.0.1 -o UsePAM=yes \
        -o AuthenticationMethods=publickey -o PermitRootLogin=forced-commands-only \
        -o "AuthorizedKeysFile=$dir/authorized_keys" -o "PidFile=$dir/pid"
    ssh -F /dev/null -p 2222 -o BatchMode=yes -o StrictHostKeyChecking=yes \
        -o "UserKnownHostsFile=$dir/known_hosts" -i "$dir/key" root@127.0.0.1 scrub
    kill "$(<"$dir/pid")"
    rm -r -- "$dir"
}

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
# Once the helper runs, zfsui may scrub and trim tank and change datasets under
# tank/media, and nothing else. The checker compares the exact commands.
writes=false
allowed_write='^> [0-9.:-]+ (zpool (scrub|trim)( -[psc])? -- tank|zfs (snapshot|set|inherit( -r)?|create .*|clone|destroy( -r)?|rollback( -r)?|change-key .*|load-key( -L file:///proc/[0-9]+/fd/[0-9]+)?|unload-key) -- .*)$'
allowed_property=$'^[<>] tank/media(/[^\t]+)?\t(compression|atime|recordsize|quota|reservation|volsize|refreservation)\t|^> tank/media/private\tkeylocation\t'
allowed_feature=$'^< tank\tfeature@(livelist|encryption)\tenabled\tlocal$|^> tank\tfeature@(livelist|encryption)\tactive\tlocal$'
: >allowed
: >allowed_properties
: >allowed_features
verify() {
    state >now
    diff expected now | grep -E '^[<>]' >./delta || true
    if $writes; then
        grep -E "$allowed_write" delta >>allowed || true
        grep -E "$allowed_property" delta >>allowed_properties || true
        grep -E "$allowed_feature" delta >>allowed_features || true
        grep -Ev "$allowed_write" delta | grep -Ev "$allowed_property" | grep -Ev "$allowed_feature" >>drift || true
    else
        cat delta >>drift
    fi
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
    zfs get -jp -t filesystem,volume guid,compression,quota,encryption,keystatus,origin,encryptionroot,keyformat,keylocation >"$dir/properties"
    # An empty host may answer with a diagnostic; the browser tests only read these with pools.
    zfs list -jp -t snapshot -o name,guid,creation >"$dir/snapshots" 2>/dev/null || true
    zfs get -jp -t filesystem,volume guid,compression,atime,recordsize,quota,reservation,volsize,volblocksize \
        >"$dir/settable" 2>/dev/null || true
    zpool status -jpt >"$dir/tasks"
    : >"$dir/rollback"
    if [[ -f /mnt/media/docs/sample.txt ]]; then
        cp /mnt/media/docs/sample.txt "$dir/rollback"
    fi
    printf '{}\n' >"$dir/restored"
    if [[ -f /mnt/media/docs/remove-me.restored ]]; then
        jq -nc --rawfile copy /mnt/media/docs/remove-me.restored --rawfile race /mnt/media/docs/race \
            --arg copy_stat "$(stat -c '%u:%g:%a:%y' /mnt/media/docs/remove-me.restored)" \
            --arg snapshot_stat "$(stat -c '%u:%g:%a:%y' /mnt/media/docs/.zfs/snapshot/recovery/remove-me)" \
            '{copy:$copy,race:$race,copy_stat:$copy_stat,snapshot_stat:$snapshot_stat}' >"$dir/restored"
    fi
    for device in /sys/block/*; do
        echo "${device##*/} $(<"$device/removable")"
    done >"$dir/block"
    jq -nc --arg step "$1" --rawfile list "$dir/list" --rawfile status "$dir/status" \
        --rawfile datasets "$dir/datasets" --rawfile properties "$dir/properties" \
        --rawfile snapshots "$dir/snapshots" --rawfile settable "$dir/settable" --rawfile tasks "$dir/tasks" --rawfile cli /run/cli.json \
        --rawfile diskstats /proc/diskstats --rawfile block "$dir/block" --rawfile rollback "$dir/rollback" --slurpfile restored "$dir/restored" \
        'def doc: if . == "" then null else fromjson end;
        {step: $step, list: ($list | doc), status: ($status | doc),
         datasets: ($datasets | doc), properties: ($properties | doc), tasks: ($tasks | doc),
         snapshots: ($snapshots | doc), settable: ($settable | doc), cli: ($cli | doc), diskstats: $diskstats, block: $block, rollback: $rollback, restored: $restored[0]}'
}
# Local commands as an SSH user would run them; root must be refused (ADR 0019).
cli() {
    local name=$1 user=$2 rc=0
    shift 2
    local run=(env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin)
    [[ $user != root ]] && run=(setpriv --reuid="$user" --regid="$user" --init-groups "${run[@]}")
    "${run[@]}" "$@" >/run/cli.out 2>/run/cli.err || rc=$?
    jq -nc --arg name "$name" --argjson exit "$rc" --rawfile out /run/cli.out --rawfile err /run/cli.err \
        '{($name): {exit: $exit, out: $out, err: $err}}' >>/run/cli.parts
}
# Storage state and the watched paths must be unchanged by the commands.
cli_check() {
    state >/run/cli.before
    "$@"
    state >/run/cli.after
    local same=false
    if cmp -s /run/cli.before /run/cli.after &&
        [[ -z $(find /etc /home/alice /usr/local -newer /run/cli.before -print -quit) ]]; then
        same=true
    fi
    jq -nc --argjson same "$same" '{unchanged: $same}' >>/run/cli.parts
    jq -s add /run/cli.parts >/run/cli.json
}
status_commands() {
    cli status alice /usr/local/bin/zfsui status
    # Scrub progress changes allocation each sync, so read root right after.
    zpool list -jp -o name,guid,health,size,allocated,free | jq -c '{root_list: .}' >>/run/cli.parts
    cli tasks alice /usr/local/bin/zfsui tasks
    cli root root /usr/local/bin/zfsui status
}
# Other accounts and root on alice's helper socket (ADR 0022).
peer_commands() {
    local sock
    sock=/run/zfsui/$(id -u alice).sock
    cli peer-bob bob /usr/bin/python3 /usr/local/lib/zfsui-lab/peer.py "$sock"
    cli peer-root root /usr/bin/python3 /usr/local/lib/zfsui-lab/peer.py "$sock"
    cli peer-alice alice /usr/bin/python3 /usr/local/lib/zfsui-lab/peer.py "$sock"
}
# Previews as an SSH user would run them, next to the browser; root is refused.
plan_commands() {
    cli plan-scrub alice /usr/local/bin/zfsui plan scrub start tank
    cli plan-inherit alice /usr/local/bin/zfsui plan inherit tank/media compression
    cli plan-taken alice /usr/local/bin/zfsui plan snapshot tank/media@taken --recursive
    cli plan-root root /usr/local/bin/zfsui plan scrub start tank
}
follow_commands() {
    cli tasks alice /usr/local/bin/zfsui tasks
    cli follow alice timeout --preserve-status -s INT 6 /usr/local/bin/zfsui tasks follow
}
: >drift
: >changed
snapshot

# setpriv execs zfsui, so $server is the server itself and receives SIGTERM.
# strace runs as root, attached from outside, to record zfsui's network calls.
serve_mode=(--read-only)
start_server() {
    setpriv --reuid=alice --regid=alice --init-groups /usr/local/bin/zfsui serve "${serve_mode[@]}" --port 18080 >>/run/zfsui.log 2>&1 &
    server=$!
    for _ in {1..50}; do
        ss -ltnH 'sport = :18080' | grep -q 127.0.0.1 && break
        sleep 0.2
    done
    ss -ltnH 'sport = :18080' | grep -q 127.0.0.1
    strace -f -qq -s 0 -e trace=accept4,connect,sendto,sendmsg -o "/run/strace.$server" -p "$server" &
    tracer=$!
    for _ in {1..50}; do
        grep -q "^TracerPid:[[:space:]]*$tracer$" "/proc/$server/status" && return
        sleep 0.1
    done
    return 1
}
# alice starts the helper through her narrow sudo rule, as an operator would.
helper=
helper_exits=()
start_helper() {
    setpriv --reuid=alice --regid=alice --init-groups sudo -n /usr/local/bin/zfsui helper "$@" >>/run/helper.log 2>&1 &
    helper=$!
    for _ in {1..50}; do
        [[ -S /run/zfsui/$(id -u alice).sock ]] && return
        sleep 0.2
    done
    return 1
}
stop_helper() {
    local code=0
    kill -TERM "$helper"
    wait "$helper" || code=$?
    helper_exits+=("$code")
    [[ ! -e /run/zfsui/$(id -u alice).sock ]]
}
# A helper on a real terminal, for stopping it during a write (ADR 0035).
terminal=
helper_pid() { pgrep -f '^/usr/local/bin/zfsui helper --datasets tank/media$'; }
start_terminal() {
    python3 /usr/local/lib/zfsui-lab/terminal.py \
        setpriv --reuid=alice --regid=alice --init-groups sudo -n /usr/local/bin/zfsui helper --datasets tank/media \
        >>/run/helper.log 2>&1 &
    terminal=$!
    # A killed helper leaves its socket file behind, so ask for an answer instead.
    for _ in {1..50}; do
        python3 /usr/local/lib/zfsui-lab/peer.py "/run/zfsui/$(id -u alice).sock" >/dev/null && return
        sleep 0.2
    done
    return 1
}
# Stop the helper while its native write waits, then start another one.
interrupt_write() {
    local write
    for _ in {1..100}; do
        [[ -s /opt/slow/started ]] && break
        sleep 0.1
    done
    write=$(</opt/slow/started)
    case $1 in
        ctrl-c) kill -USR1 "$terminal" ;;
        close) kill -KILL "$terminal" ;;
        kill) kill -KILL "$(helper_pid)" ;;
    esac
    wait "$terminal" || true
    for _ in {1..50}; do
        helper_pid >/dev/null || break
        sleep 0.1
    done
    ! helper_pid >/dev/null
    kill -0 "$write"
    start_terminal
}
restarts=()
stop_server() {
    local code=0
    kill -TERM "$server"
    wait "$server" || code=$?
    wait "$tracer"
    restarts+=("$code")
}
start_server
# Compare the browser's denied history with the foreground account's own diagnostics.
for source in zed units; do
    filter=(-t zed)
    if [[ $source == units ]]; then filter=(-u 'zfs-scrub@*.service' -u 'zfs-trim@*.service'); fi
    rc=0
    setpriv --reuid=alice --regid=alice --init-groups env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin \
        /usr/bin/journalctl --system --no-pager -o json -n 200 --output-fields=MESSAGE,UNIT,MESSAGE_ID,_UID,_PID \
        "${filter[@]}" >/dev/null 2>"/run/$source.err" || rc=$?
    echo "Journal probe: $source, exit $rc"
done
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
    : >/run/cli.parts
    : >/run/cli.json
    echo "Harness step at $SECONDS s: $step"
    case $step in
        inventory)
            zfs set compression=lz4 tank
            zfs create -o mountpoint=/mnt/media -o quota=128M tank/media
            zfs create -u tank/media/photos
            zfs create -V 32M tank/volume
            zpool create -o compatibility=legacy -m none archive mirror /dev/vdc /dev/vdd
            zpool offline -f archive /dev/vdd
            ;;
        change)
            zfs set compression=zstd tank/media
            zfs snapshot -- tank@root tank/media@external tank/volume@external
            ;;
        remove) zfs destroy tank/media/photos ;;
        deny) chmod 0600 /dev/zfs ;;
        allow) chmod 0666 /dev/zfs ;;
        # Enough data that the throttled disk keeps the scrub running for minutes.
        scrub)
            zfs create -o mountpoint=/mnt/fill tank/fill
            head -c 512M /dev/urandom >/mnt/fill/data
            zpool sync tank
            start_scrub
            ;;
        pause) zpool scrub -p tank; cli_check follow_commands ;;
        resume) zpool scrub tank ;;
        restart) stop_server; cli_check status_commands; start_server ;;
        journal) usermod -aG systemd-journal alice; stop_server; start_server ;;
        unit)
            zpool scrub -s tank
            systemctl start --no-block zfs-scrub@tank.service
            sleep 2
            ;;
        # The unit leaves a paused scrub. Start the browser test with an idle pool.
        helper)
            systemctl stop zfs-scrub@tank.service
            zpool scrub -s tank
            start_helper
            serve_mode=()
            stop_server
            start_server
            writes=true
            ;;
        observe) ;;
        ssh-resume) start_scrub ;;
        peer) cli_check peer_commands ;;
        helper-ro) stop_helper; start_helper --read-only ;;
        helper-stop) stop_helper ;;
        # Recreate the subtree removed earlier; a sibling shares its name prefix.
        datasets)
            zfs create tank/media/photos
            zfs create tank/media-old
            zfs snapshot -- tank/media/photos@taken
            start_helper --datasets tank/media
            key_helper=$(pgrep -f '^/usr/local/bin/zfsui helper --datasets tank/media$')
            strace -f -qq -s 4096 -e trace=execve,execveat -o /run/key-exec -p "$key_helper" &
            key_tracer=$!
            for _ in {1..50}; do
                grep -q "^TracerPid:[[:space:]]*$key_tracer$" "/proc/$key_helper/status" && break
                sleep 0.1
            done
            grep -q "^TracerPid:[[:space:]]*$key_tracer$" "/proc/$key_helper/status"
            cli_check plan_commands
            ;;
        ssh-atime) zfs set atime=on tank ;;
        lifecycle-setup)
            zfs create tank/media/old
            zfs snapshot tank/media/old@one
            zfs snapshot tank/media/old@two
            zfs create tank/media/docs
            # Restores need a directory that alice could write herself (ADR 0025).
            chown alice:alice /mnt/media/docs
            mkdir /mnt/media/docs/closed
            touch /mnt/media/docs/closed/file
            printf 'before\n' >/mnt/media/docs/sample.txt
            printf 'saved report\n' >/mnt/media/docs/remove-me
            chown alice:alice /mnt/media/docs/remove-me
            chmod 0640 /mnt/media/docs/remove-me
            touch -m -d '@1600000000.123456789' /mnt/media/docs/remove-me
            touch /mnt/media/docs/from-name /mnt/media/docs/privileged
            chmod 4755 /mnt/media/docs/privileged
            ln -s /etc/passwd /mnt/media/docs/link
            truncate -s 1073741825 /mnt/media/docs/huge
            mkdir /mnt/media/docs/project
            touch /mnt/media/docs/project/file
            zfs snapshot tank/media/docs@before
            zfs snapshot tank/media/docs@recovery
            mount -t tmpfs -o size=1m tmpfs /mnt/media/docs/project
            printf 'latest\n' >/mnt/media/docs/sample.txt
            touch '/mnt/media/docs/added name'
            rm /mnt/media/docs/remove-me
            mv /mnt/media/docs/from-name /mnt/media/docs/to-name
            zfs snapshot tank/media/docs@latest
            printf 'live\n' >/mnt/media/docs/sample.txt
            zfs hold keep tank/media/docs@latest
            zfs create tank/media/marked
            zfs snapshot tank/media/marked@replicate
            zfs bookmark tank/media/marked@replicate tank/media/marked#send
            zfs create tank/media/deferred
            zfs snapshot tank/media/deferred@send
            zfs clone tank/media/deferred@send tank/media/last-clone
            zfs destroy -d tank/media/deferred@send
            zfs snapshot tank/media@clean
            zfs create tank/media/busy
            (cd /mnt/media/busy && exec sleep 600) &
            lifecycle_busy=$!
            ;;
        lifecycle-restore-race)
            umount /mnt/media/docs/project
            printf 'not replaced\n' >/mnt/media/docs/race
            ;;
        lifecycle-add-snapshot) zfs snapshot tank/media/photos@clean ;;
        lifecycle-release) zfs release keep tank/media/docs@latest ;;
        lifecycle-add-bookmark) zfs bookmark tank/media/docs@latest tank/media/docs#send ;;
        lifecycle-remove-bookmark) zfs destroy tank/media/docs#send ;;
        lifecycle-unbusy) kill "$lifecycle_busy"; wait "$lifecycle_busy" || true ;;
        key-busy)
            (cd /mnt/media/private && exec sleep 600) &
            key_busy=$!
            for _ in {1..50}; do
                [[ $(readlink "/proc/$key_busy/cwd") == /mnt/media/private ]] && break
                sleep 0.1
            done
            [[ $(readlink "/proc/$key_busy/cwd") == /mnt/media/private ]]
            ;;
        key-unbusy) kill "$key_busy"; wait "$key_busy" || true ;;
        key-file-setup)
            install -d -m 0700 /run/zfsui-keys
            head -n 1 /mnt/seed/key-input >/run/zfsui-keys/passphrase
            chmod 0600 /run/zfsui-keys/passphrase
            zfs create -o encryption=on -o keyformat=passphrase -o keylocation=file:///run/zfsui-keys/passphrase tank/media/key-file
            zfs unmount tank/media/key-file
            zfs unload-key tank/media/key-file
            chmod 0644 /run/zfsui-keys/passphrase
            ;;
        key-file-mode) chmod 0400 /run/zfsui-keys/passphrase ;;
        # From here on `zfs snapshot` waits until the harness releases it. /run is noexec.
        slow-setup)
            stop_helper
            wait "$key_tracer"
            mkdir /opt/slow
            cp /usr/sbin/zfs /opt/slow/zfs
            cat >/opt/slow/wrapper <<'SLOW'
#!/bin/bash
if [[ ${1-} == snapshot ]]; then
    echo $$ >/opt/slow/started
    until [[ -e /opt/slow/release ]]; do sleep 0.1; done
fi
exec /opt/slow/zfs "$@"
SLOW
            chmod 0755 /opt/slow/wrapper
            mount --bind /opt/slow/wrapper /usr/sbin/zfs
            start_terminal
            ;;
        slow-ctrl-c) interrupt_write ctrl-c ;;
        slow-close) interrupt_write close ;;
        slow-kill) interrupt_write kill ;;
        slow-release)
            touch /opt/slow/release
            write=$(</opt/slow/started)
            for _ in {1..100}; do
                kill -0 "$write" 2>/dev/null || break
                sleep 0.1
            done
            ! kill -0 "$write" 2>/dev/null
            rm /opt/slow/release /opt/slow/started
            ;;
        slow-end)
            kill -USR1 "$terminal"
            wait "$terminal"
            umount /usr/sbin/zfs
            start_helper --datasets tank/media
            ;;
        replace-root)
            zfs rename tank/media tank/moved
            zfs create tank/media
            ;;
        datasets-stop) stop_helper ;;
        empty)
            zpool history -il tank >/run/key-history
            zpool export -a
            ;;
        *) break ;;
    esac
    steps+=("$step")
    case $step in inventory|change|remove) zpool sync ;; esac
    udevadm settle
    snapshot
    # Let the previous shared inventory expire before testing a new host state.
    case $step in inventory|change|remove|deny|allow|empty|lifecycle-setup|key-file-setup) sleep 2 ;; esac
    reading "$step" >&3
done

kill "$forwarder"
running=false
kill -0 "$server" 2>/dev/null && running=true
kill -TERM "$server"
exit_code=0
wait "$server" || exit_code=$?
wait "$tracer"
verify
changed=$(jq -R . changed | jq -s .)
# Count IP destinations without exporting payloads or addresses.
traced=$(wc -l /run/strace.* | awk 'END {print $1}')
outgoing=$(awk '/(connect|sendto|sendmsg)\(/ && /AF_INET/ {n++} END {print n+0}' /run/strace.*)
password_logged=false
touch /run/helper.log
if grep -qFf /mnt/seed/password /run/zfsui.log /run/helper.log; then
    echo 'Found guest credentials in a log; withholding report.'
    exit 1
fi
key_logged=false
if [[ -f /run/key-exec ]]; then
    # Capture diagnostics for the scan without exporting them.
    [[ -s /run/key-history ]] || zpool history -il tank >/run/key-history
    journalctl --no-pager >/run/key-journal
    if grep -qFf /mnt/seed/key-input /run/key-exec /run/key-history /run/key-journal /run/zfsui.log /run/helper.log allowed drift; then
        echo 'Found key material in guest diagnostics; withholding report.'
        exit 1
    fi
fi
restart_exits=$(jq -n --args '$ARGS.positional | map(tonumber)' -- "${restarts[@]}")
helper_exit_codes=$(jq -n --args '$ARGS.positional | map(tonumber)' -- "${helper_exits[@]}")
jq -n --argjson running "$running" --argjson exit "$exit_code" --argjson changed "$changed" \
    --argjson password_logged "$password_logged" --argjson key_logged "$key_logged" --rawfile log /run/zfsui.log \
    --rawfile zed_error /run/zed.err --rawfile unit_error /run/units.err \
    --rawfile drift drift --arg rustc "$(rustc --version)" --argjson restarts "$restart_exits" \
    --argjson traced "$traced" --argjson outgoing "$outgoing" --args \
    --rawfile allowed allowed --rawfile allowed_properties allowed_properties --rawfile allowed_features allowed_features --rawfile helper_log /run/helper.log --argjson helper_exits "$helper_exit_codes" \
    '{rustc: $rustc, running_until_stop: $running, exit_after_sigterm: $exit,
      restart_exits: $restarts, traced_calls: $traced, outgoing: $outgoing,
      allowed_writes: ($allowed | split("\n") | map(select(. != ""))), helper_exits: $helper_exits,
      allowed_properties: ($allowed_properties | split("\n") | map(select(. != ""))),
      allowed_features: ($allowed_features | split("\n") | map(select(. != ""))),
      helper_log: $helper_log,
      journal_diagnostics: [$zed_error, $unit_error],
      storage_unchanged: ($drift == ""), drift: $drift, steps: $ARGS.positional,
      changed_files: $changed, password_logged: $password_logged, key_logged: $key_logged, server_log: $log}' -- "${steps[@]}" \
    >"$ports.report"
