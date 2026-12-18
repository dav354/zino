#!/usr/bin/env bash
set -euo pipefail

scenario=${1:-zfs}
if (( $# > 1 || EUID == 0 )) || [[ $scenario != @(zfs|pam) ]]; then
    echo 'Run as a regular user with an optional scenario: zfs or pam. Host disks are not accepted.' >&2
    exit 1
fi

build=20261217-2695
url="https://cloud.debian.org/images/cloud/trixie/$build/debian-13-generic-amd64-$build.qcow2"
sha512=9f1a8c1fbca490070086a4c815400a9e6da6815aabe14cc855f295177feb51b4d24eb88beeafcd8979231f7b0571b03cea264aa4a1c4eb8e18fcbcf8fb953c96
base=$(nix-prefetch-url --type sha512 --print-path "$url" "$sha512" | tail -n 1)
[[ -f $base && $base == /nix/store/* ]]

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
work=$(mktemp -d /tmp/zfsui-lab.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
cp "$(dirname "$0")/$scenario-guest.sh" "$work/user-data"
cd "$work"
printf 'instance-id: zfsui-lab\nlocal-hostname: zfsui-lab\n' >meta-data
seed=(user-data meta-data)
if [[ $scenario == pam ]]; then
    # Ship the working tree and vendored crates so the guest builds offline with Debian's cargo.
    mkdir -p src/.cargo
    git -C "$repo" ls-files -z | tar -C "$repo" --null -T - -cf - | tar -C src -xf -
    (cd src && cargo vendor --locked vendor 2>/dev/null >.cargo/config.toml && grep -q vendored-sources .cargo/config.toml)
    tar -C src -cf src.tar .
    seed+=(src.tar)
fi
xorriso -as mkisofs -quiet -V cidata -J -r -o seed.iso "${seed[@]}" >&2
qemu-img create -q -f qcow2 -F qcow2 -b "$base" system.qcow2 12G
qemu-img create -q -f qcow2 pool.qcow2 1G

# No host mounts, port forwards or caller-supplied drive paths.
echo "Booting Debian for the $scenario scenario…" >&2
timeout --kill-after=10s 20m qemu-system-x86_64 \
    -accel kvm -cpu host -smp 4 -m 4096 -display none -monitor none -no-reboot \
    -smbios type=1,serial=zfsui-lab -nic user,model=virtio-net-pci \
    -drive file=system.qcow2,format=qcow2,if=none,id=system \
    -device virtio-blk-pci,drive=system,bootindex=1 \
    -drive file=pool.qcow2,format=qcow2,if=none,id=pool \
    -device virtio-blk-pci,drive=pool,serial=zfsui-pool \
    -drive file=seed.iso,format=raw,media=cdrom,readonly=on \
    -serial file:console -device virtio-serial-pci \
    -chardev file,id=progress,path=progress \
    -device virtserialport,chardev=progress,name=org.zfsui.progress \
    -chardev file,id=report,path=report.json \
    -device virtserialport,chardev=report,name=org.zfsui.report
if [[ ! -s report.json ]]; then
    tail -n 25 progress >&2
    echo 'Guest returned no report.' >&2
    exit 1
fi
jq -e . report.json
# shellcheck disable=SC2016 # $e is a jq variable
case $scenario in
    zfs) check='all(.baseline[], .empty[], .healthy[]; .exit == 0)' ;;
    pam) check='.secrets_in_journal == false and (.probes | length > 0) and
        (.binding | length > 0 and all(.[]; .expected as $e | .output | startswith($e)))' ;;
esac
if ! jq -e "$check" report.json >/dev/null; then
    echo 'The guest report failed its scenario check. Review it before using the output.' >&2
    exit 1
fi
