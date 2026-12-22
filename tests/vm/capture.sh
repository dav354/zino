#!/usr/bin/env bash
set -euo pipefail

scenario=${1:-zfs}
if (( $# > 1 || EUID == 0 )) || [[ $scenario != @(zfs|pam|e2e|tasks|metrics|helper|datasets|lifecycle) ]]; then
    echo 'Run as a regular user with an optional scenario: zfs, pam, e2e, tasks, metrics, helper, datasets or lifecycle. Host disks are not accepted.' >&2
    exit 1
fi
# e2e forwards this host loopback port to the guest; the Host header must match zfsui's port.
port=18080
if [[ $scenario == e2e ]] && (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then
    echo "Port $port on 127.0.0.1 is in use." >&2
    exit 1
fi

build=20261217-2695
url="https://cloud.debian.org/images/cloud/trixie/$build/debian-13-generic-amd64-$build.qcow2"
sha512=9f1a8c1fbca490070086a4c815400a9e6da6815aabe14cc855f295177feb51b4d24eb88beeafcd8979231f7b0571b03cea264aa4a1c4eb8e18fcbcf8fb953c96
base=$(nix-prefetch-url --type sha512 --print-path "$url" "$sha512" | tail -n 1)
[[ -f $base && $base == /nix/store/* ]]

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
work=$(mktemp -d /tmp/zfsui-lab.XXXXXXXX)
qemu=
cleanup() {
    [[ -n $qemu ]] && kill "$qemu" 2>/dev/null
    rm -rf -- "$work"
}
trap cleanup EXIT
cp "$(dirname "$0")/$scenario-guest.sh" "$work/user-data"
cd "$work"
printf 'instance-id: zfsui-lab\nlocal-hostname: zfsui-lab\n' >meta-data
seed=(user-data meta-data)
if [[ $scenario == @(pam|e2e) ]]; then
    # Ship the working tree and vendored crates so the guest builds offline.
    mkdir -p src/.cargo
    git -C "$repo" ls-files -z | tar -C "$repo" --null -T - -cf - | tar -C src -xf -
    (cd src && cargo vendor --locked vendor 2>/dev/null >.cargo/config.toml && grep -q vendored-sources .cargo/config.toml)
    tar -C src -cf src.tar .
    seed+=(src.tar)
fi
if [[ $scenario == e2e ]]; then
    # A throwaway password for the guest's test account, shared with Playwright.
    od -An -N18 -tx1 /dev/urandom | tr -d ' \n' >password
    for _ in {1..2}; do
        od -An -N18 -tx1 /dev/urandom | tr -d ' \n'
        printf '\n'
    done >key-input
    seed+=(password key-input)
fi
xorriso -as mkisofs -quiet -V cidata -J -r -o seed.iso "${seed[@]}" >&2
qemu-img create -q -f qcow2 -F qcow2 -b "$base" system.qcow2 12G
qemu-img create -q -f qcow2 pool.qcow2 1G

# No host mounts or caller-supplied drive paths. Only e2e forwards host loopback.
nic=user,model=virtio-net-pci
extra=()
# tasks: slow reads keep scrubs and resilvers observable; discard enables TRIM.
# e2e reads more slowly so its scrub outlasts a restart of zfsui.
disk=
case $scenario in
    tasks | helper) disk=,discard=unmap,throttling.bps-read=8388608 ;;
    e2e) disk=,discard=unmap,throttling.bps-read=2097152 ;;
esac
if [[ $scenario == @(zfs|e2e|tasks|metrics|helper|datasets) ]]; then
    for name in mirror1 mirror2; do
        qemu-img create -q -f qcow2 "$name.qcow2" 1G
        extra+=(-drive "file=$name.qcow2,format=qcow2,if=none,id=$name$disk"
            -device "virtio-blk-pci,drive=$name,serial=zfsui-$name")
    done
fi
if [[ $scenario == e2e ]]; then
    nic+=",hostfwd=tcp:127.0.0.1:$port-:18081"
    # Playwright names harness steps on control.in; the guest answers on control.out.
    mkfifo control.in control.out
    extra+=(-chardev 'file,id=ready,path=ready.json'
        -device 'virtserialport,chardev=ready,name=org.zfsui.ready'
        -chardev 'pipe,id=control,path=control'
        -device 'virtserialport,chardev=control,name=org.zfsui.control')
fi
echo "Booting Debian for the $scenario scenario…" >&2
timeout --kill-after=10s 30m qemu-system-x86_64 \
    -accel kvm -cpu host -smp 4 -m 4096 -display none -monitor none -no-reboot \
    -smbios type=1,serial=zfsui-lab -nic "$nic" \
    -drive file=system.qcow2,format=qcow2,if=none,id=system \
    -device virtio-blk-pci,drive=system,bootindex=1 \
    -drive "file=pool.qcow2,format=qcow2,if=none,id=pool$disk" \
    -device virtio-blk-pci,drive=pool,serial=zfsui-pool \
    -drive file=seed.iso,format=raw,media=cdrom,readonly=on \
    -serial file:console -device virtio-serial-pci \
    -chardev file,id=progress,path=progress \
    -device virtserialport,chardev=progress,name=org.zfsui.progress \
    -chardev file,id=report,path=report.json \
    -device virtserialport,chardev=report,name=org.zfsui.report \
    "${extra[@]}" &
qemu=$!

browser=0
if [[ $scenario == e2e ]]; then
    # Hold the control FIFO open so QEMU never sees EOF before we answer.
    exec 4<>control.in
    until jq -e . ready.json >/dev/null 2>&1; do
        if ! kill -0 "$qemu" 2>/dev/null; then
            tail -n 25 progress >&2
            echo 'Guest stopped before zfsui was ready.' >&2
            exit 1
        fi
        sleep 5
    done
    echo 'zfsui is running in the guest; starting Playwright…' >&2
    ZFSUI_URL="http://127.0.0.1:$port" ZFSUI_USER=alice ZFSUI_PASSWORD="$(<password)" \
        ZFSUI_REFERENCE="$work/ready.json" ZFSUI_OUTPUT="$work/playwright" ZFSUI_CONTROL="$work/control" \
        ZFSUI_KEY_INPUT="$work/key-input" \
        playwright test --config "$repo/tests/e2e/playwright.config.js" >browser.log 2>&1 || browser=$?
    echo 'done' >&4
    if grep -qFf key-input browser.log; then
        echo 'Found key material in the browser log; withholding output.' >&2
        browser=1
    else
        cat browser.log >&2
    fi
fi
wait "$qemu" || true
qemu=
if [[ ! -s report.json ]]; then
    tail -n 25 progress >&2
    echo 'Guest returned no report.' >&2
    exit 1
fi
if [[ $scenario == e2e ]] && grep -qFf key-input report.json; then
    echo 'Found key material in the guest report; withholding output.' >&2
    exit 1
fi
jq -e . report.json
# shellcheck disable=SC2016 # $e is a jq variable
case $scenario in
    zfs) check='all(.healthy[], .inventory[]; .exit == 0 and .stderr == "") and
        (.inventory | map(.argv)) == (.empty | map(.argv))' ;;
    pam) check='.secrets_in_journal == false and (.probes | length > 0) and
        (.binding | length > 0 and all(.[]; .expected as $e | .output | startswith($e))) and
        (.access | map([.caller, .scenario])) == [
          ["locked", "denied"], ["expired", "denied"], ["stale", "denied"],
          ["alice", "unavailable"], ["alice", "idle"], ["alice", "lifetime"], ["alice", "logout"]
        ]' ;;
    e2e) check='.running_until_stop and .exit_after_sigterm == 0 and .storage_unchanged and
        .changed_files == [] and .password_logged == false and .key_logged == false and
        .restart_exits == [0, 0, 0] and .traced_calls > 0 and .outgoing == 0 and
        .steps == ["inventory", "change", "remove", "deny", "allow",
          "scrub", "restart", "pause", "resume", "journal", "unit",
          "helper", "observe", "observe", "ssh-resume", "observe", "observe", "observe", "observe",
          "observe", "observe", "observe", "observe", "peer", "helper-ro", "helper-stop",
          "datasets", "observe", "observe", "observe", "observe", "ssh-atime", "observe",
          "observe", "observe", "observe", "observe", "observe",
          "lifecycle-setup", "lifecycle-restore-race", "observe", "observe", "lifecycle-add-snapshot", "observe", "observe",
          "lifecycle-release", "lifecycle-add-bookmark", "lifecycle-remove-bookmark", "observe", "lifecycle-unbusy",
          "key-busy", "key-unbusy", "observe", "observe", "observe", "observe", "observe", "observe",
          "key-file-setup", "key-file-mode", "observe",
          "slow-setup", "slow-ctrl-c", "slow-release", "slow-close", "slow-release", "slow-kill", "slow-release", "slow-end", "replace-root", "datasets-stop", "empty"] and
        .helper_exits == [0, 0, 0, 0] and
        .allowed_features == ["< tank\tfeature@livelist\tenabled\tlocal", "> tank\tfeature@livelist\tactive\tlocal",
          "< tank\tfeature@encryption\tenabled\tlocal", "> tank\tfeature@encryption\tactive\tlocal"] and
        (.allowed_writes | map(sub("^> [0-9.:-]+ "; "") | sub("file:///proc/[0-9]+/fd/[0-9]+"; "file://validated"))) == [
          "zpool scrub -- tank", "zpool scrub -p -- tank", "zpool scrub -p -- tank", "zpool scrub -- tank",
          "zpool scrub -s -- tank", "zpool trim -- tank", "zpool trim -s -- tank", "zpool trim -- tank",
          "zpool trim -c -- tank",
          "zfs snapshot -- tank/media/photos@single",
          "zfs snapshot -- tank/media@browser tank/media/photos@browser",
          "zfs inherit -- compression tank/media", "zfs set -- quota=none tank/media",
          "zfs set -- atime=off tank/media/photos",
          "zfs create -o atime=off -o recordsize=1048576 -- tank/media/films",
          "zfs inherit -r -- atime tank/media",
          "zfs create -V 16777216 -b 16384 -- tank/media/vm-disk",
          "zfs clone -- tank/media@browser tank/media/check",
          "zfs destroy -r -- tank/media/old",
          "zfs destroy -r -- tank/media@clean",
          "zfs rollback -- tank/media/docs@latest",
          "zfs rollback -r -- tank/media/docs@before",
          "zfs create -o encryption=on -o keyformat=passphrase -o keylocation=prompt -- tank/media/private",
          "zfs unload-key -- tank/media/private", "zfs load-key -- tank/media/private",
          "zfs change-key -o keyformat=passphrase -o keylocation=prompt -- tank/media/private",
          "zfs unload-key -- tank/media/private", "zfs load-key -- tank/media/private",
          "zfs load-key -L file://validated -- tank/media/key-file"] and
        .allowed_properties == [
          "< tank/media\tcompression\tzstd\tlocal", "< tank/media\tquota\t128M\tlocal",
          "> tank/media\tquota\tnone\tlocal", "> tank/media/photos\tatime\toff\tlocal",
          "> tank/media/films\trecordsize\t1M\tlocal", "> tank/media/films\tatime\toff\tlocal",
          "< tank/media/films\tatime\toff\tlocal", "< tank/media/photos\tatime\toff\tlocal",
          "> tank/media/vm-disk\tvolsize\t16M\tlocal", "> tank/media/vm-disk\trefreservation\t18M\tlocal",
          "> tank/media/private\tkeylocation\tprompt\tlocal"] and
        (.helper_log | test("op=scrub.start pool=tank result=done") and
          test("op=scrub.pause pool=tank result=done") and test("op=scrub.stop pool=tank result=done") and
          test("op=trim.start pool=tank result=done") and test("op=trim.suspend pool=tank result=done") and
          test("op=trim.cancel pool=tank result=done") and test("refused peer uid=0") and
          test("op=scrub.start pool=tank result=read_only") and
          test("op=dataset.snapshot dataset=tank/media targets=2 result=done") and
          test("op=dataset.snapshot dataset=tank/media/photos targets=1 result=done") and
          test("op=dataset.inherit dataset=tank/media property=compression result=done") and
          test("op=dataset.set dataset=tank/media property=quota result=done") and
          test("op=dataset.set dataset=tank/media/photos property=atime result=done") and
          test("op=dataset.create dataset=tank/media/films type=filesystem result=done") and
          test("op=dataset.reset dataset=tank/media property=atime result=done") and
          test("op=dataset.create dataset=tank/media/vm-disk type=volume result=done") and
          test("op=dataset.create dataset=tank/media/too-large type=volume result=command_failed") and
          test("op=dataset.clone snapshot=tank/media@browser target=tank/media/check result=done") and
          ([scan("op=dataset.compare dataset=tank/media/docs result=done")] | length == 2) and
          ([scan("op=dataset.restore result=done")] | length == 1) and
          test("op=dataset.destroy target=tank/media/old result=done") and
          test("op=dataset.destroy target=tank/media@clean result=done") and
          test("op=dataset.rollback target=tank/media/docs@latest result=done") and
          test("op=dataset.rollback target=tank/media/docs@before result=done") and
          test("op=dataset.destroy target=tank/media/busy result=command_failed") and
          test("op=dataset.create dataset=tank/media/private type=filesystem result=done") and
          test("op=dataset.unload-key dataset=tank/media/private result=key_unchanged") and
          ([scan("op=dataset.load-key dataset=tank/media/private result=key_unchanged")] | length == 2) and
          test("op=dataset.change-key dataset=tank/media/private result=done") and
          test("op=dataset.load-key dataset=tank/media/key-file result=unsafe_key_file") and
          test("op=dataset.load-key dataset=tank/media/key-file result=done") and
          ([scan("op=dataset.snapshot dataset=tank/media/photos targets=1 result=busy")] | length == 3) and
          test("op=dataset.restore_preview result=target_not_writable") and
          test("op=dataset.scope result=scope_changed"))' ;;
    tasks) check='.timers_present' ;;
    helper) check='(.zpool | length) == 16 and (.socket | length) == 6' ;;
    datasets | lifecycle) check='(.probes | length > 0) and all(.probes[]; .exit != 124)' ;;
    metrics) check='(.phases | map(.name)) == ["idle", "cpu", "raw-disk", "loopback", "pool"]' ;;
esac
if ! jq -e "$check" report.json >/dev/null; then
    echo 'The guest report failed its scenario check. Review it before using the output.' >&2
    exit 1
fi
if [[ $scenario == zfs ]]; then
    jq '{kernel, baseline, empty, denied}, (.inventory[].stdout | fromjson)' report.json |
        jq -L "$repo/tests/fixtures" -se 'include "inventory"; check_inventory' >/dev/null || {
            echo 'Unexpected ZFS observations. Check the inventory, empty host and permission failures.' >&2
            exit 1
        }
fi
if [[ $scenario == tasks ]]; then
    jq -L "$repo/tests/fixtures" -e 'include "tasks"; check_tasks' report.json >/dev/null || {
        echo 'Unexpected task observations. Check the stages, journal access and denied probes.' >&2
        exit 1
    }
fi
if [[ $scenario == metrics ]]; then
    jq -L "$repo/tests/fixtures" -e 'include "metrics"; check_metrics' report.json >/dev/null || {
        echo 'Unexpected metric readings. Check permissions and the workload deltas.' >&2
        exit 1
    }
fi
if [[ $scenario == helper ]]; then
    jq -L "$repo/tests/fixtures" -e 'include "helper"; check_helper' report.json >/dev/null || {
        echo 'Unexpected helper observations. Check sudo, the socket peers and the zpool results.' >&2
        exit 1
    }
fi
if [[ $scenario == datasets ]]; then
    jq -L "$repo/tests/fixtures" -e 'include "datasets"; check_datasets' report.json >/dev/null || {
        echo 'Unexpected dataset observations. Check sudo scope, snapshots and property sources.' >&2
        exit 1
    }
fi
if [[ $scenario == lifecycle ]]; then
    jq -L "$repo/tests/fixtures" -e 'include "lifecycle"; check_lifecycle' report.json >/dev/null || {
        echo 'Unexpected lifecycle observations. Check privileges, dependents, passphrases and openat2.' >&2
        exit 1
    }
fi
if (( browser != 0 )); then
    echo "Playwright failed with exit code $browser." >&2
    exit 1
fi
