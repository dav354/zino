#!/usr/bin/env bash
# Install, update, remove and purge a package on a disposable machine with systemd: tests/package.sh FILE.deb
# With E the trap below also reports what fails in a function.
set -Eeuo pipefail
export LC_ALL=C DEBIAN_FRONTEND=noninteractive
deb=$(realpath "$1")
[[ $EUID == 0 ]] || exec sudo --preserve-env=CI "$0" "$deb"
if [[ ${CI:-} != true && $(</sys/class/dmi/id/product_serial) != zino-lab ]]; then
    echo "Only for a CI runner or a guest of the lab." >&2
    exit 1
fi
if dpkg --status zino &>/dev/null || getent passwd zino; then
    echo "Zino or its account is already here." >&2
    exit 1
fi
trap '{ echo "Failed at line $LINENO."; journalctl --no-pager -n 40 -u "zino*"; systemctl --no-pager status "zino*"; } >&2' ERR

units=(zino.socket zino.service zino-helper.service)
settings=/etc/default/zino
native=(/etc/samba/zino.conf /etc/exports.d/zino.exports)
work=$(mktemp -d)

step() { echo "== $*"; }
put() { apt-get install -y --allow-downgrades --reinstall "$deb"; }
pids() { systemctl show --property MainPID --value zino.service zino-helper.service; }

runs() {
    local unit
    # A service that ends at once is active for a moment.
    sleep 2
    # Given several units, both commands succeed if one of them does.
    for unit in "${units[@]}"; do
        systemctl is-enabled "$unit"
        systemctl is-active "$unit"
    done
    answers
    curl --fail --silent --show-error --output /dev/null --retry 5 --retry-connrefused http://127.0.0.1:8080/
}

# The helper says hello to the account of the service only.
answers() {
    runuser --user zino -- python3 -c '
import os, socket
with socket.socket(socket.AF_UNIX) as helper:
    helper.settimeout(5)
    helper.connect(f"/run/zino/{os.getuid()}.sock")
    helper.sendall(b"{\"version\":1,\"op\":\"hello\"}\n")
    print(helper.recv(4096).decode().strip())
' | tee "$work/hello"
    grep --quiet --line-regexp --fixed-strings '{"read_only":false,"payload":"none"}' "$work/hello"
}

# Another account tries to take the port until the file `stop` is there, then says how often it could.
thief() {
    runuser --user nobody -- python3 -c '
import errno, os, socket, sys, time
tries = taken = 0
while not os.path.exists(sys.argv[1]):
    with socket.socket() as thief:
        thief.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            thief.bind(("127.0.0.1", 8080))
            thief.listen()
            taken += 1
        except OSError as error:
            assert error.errno == errno.EADDRINUSE, error
    tries += 1
    time.sleep(0.002)
print(f"{tries} tries, port taken {taken} times")
assert tries > 100 and not taken
' "$1"
}

# refuses REASON COMMAND...: the command must fail and name the reason.
refuses() {
    local reason=$1
    shift
    if "$@" &>"$work/log"; then
        cat "$work/log"
        return 1
    fi
    grep --fixed-strings "$reason" "$work/log"
}

step "A person has the name of the account"
useradd --create-home zino
refuses "the name zino is already taken in passwd" put
test ! -e /usr/bin/zino
test ! -e "$settings"
userdel --remove zino

step "A system account of that name has a login shell"
useradd --system --shell /bin/bash zino
refuses "usermod --shell /usr/sbin/nologin zino" put
test ! -e /usr/bin/zino
userdel zino

step "Install"
mkdir -p /etc/samba /etc/exports.d
for file in "${native[@]}"; do
    [[ -e $file ]] || echo "# written before" >"$file"
done
sha256sum "${native[@]}" >"$work/native"
put
runs
test "$(zino --version)" = "zino $(dpkg-query --show --showformat '${Version}' zino | tr '~' -)"
passwd --status zino | grep '^zino L '
id --name --groups zino | grep --word-regexp systemd-journal
getent group zino-viewer
test "$(stat --format '%U %a' "$settings")" = "root 644"
test "$(stat --format '%U %a' /var/lib/zino)" = "zino 700"

step "Options"
options() {
    sed --in-place "s|^HELPER_OPTIONS=.*|HELPER_OPTIONS=$1|" "$settings"
    systemctl restart zino-helper
}
# A missing dataset keeps nobody out.
options "--datasets tank/missing"
runs
options "--nonsense"
sleep 7
test "$(systemctl show --property ActiveState --value zino-helper)" = failed
test "$(systemctl show --property NRestarts --value zino-helper)" = 0
curl --fail --silent --show-error --output /dev/null http://127.0.0.1:8080/
options ""
runs

step "Work on files keeps the installed version"
before=$(pids)
[[ -e /run/zino/job ]] || install -D /dev/null /run/zino/job
exec 9<>/run/zino/job
flock 9
refuses "still running" put
refuses "still running" apt-get remove -y zino
test "$(pids)" = "$before"
runs
exec 9>&-

step "Update"
echo "# kept" >>"$settings"
chmod 755 "$work"
thief "$work/stop" &
thief=$!
# A native change that outlives the helper holds this lock.
[[ -e /run/zino/write.lock ]] || install -D /dev/null /run/zino/write.lock
exec 9<>/run/zino/write.lock
flock 9
put | tee "$work/log"
exec 9>&-
grep "a change is still running" "$work/log"
touch "$work/stop"
wait "$thief"
runs
test "$(pids)" != "$before"
grep '^# kept' "$settings"

step "Remove"
touch /var/lib/zino/kept
apt-get remove -y zino
if systemctl is-active "${units[@]}" || pgrep --exact zino; then exit 1; fi
test ! -e /usr/bin/zino
grep '^# kept' "$settings"
test -e /var/lib/zino/kept
sha256sum --check "$work/native"

step "Install again"
put
runs
grep '^# kept' "$settings"
test -e /var/lib/zino/kept

step "Purge"
apt-get purge -y zino
test ! -e "$settings"
test ! -e /var/lib/zino
passwd --status zino | grep '^zino L '
sha256sum --check "$work/native"
if find /etc/systemd /var/lib/systemd/deb-systemd-helper-* -name '*zino*' | grep .; then exit 1; fi
step "Passed"
