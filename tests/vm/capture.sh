#!/usr/bin/env bash
set -euo pipefail

if (( $# != 0 || EUID == 0 )); then
    echo 'Run as a regular user without arguments. Host disks are not accepted.' >&2
    exit 1
fi

build=20261217-2695
url="https://cloud.debian.org/images/cloud/trixie/$build/debian-13-generic-amd64-$build.qcow2"
sha512=9f1a8c1fbca490070086a4c815400a9e6da6815aabe14cc855f295177feb51b4d24eb88beeafcd8979231f7b0571b03cea264aa4a1c4eb8e18fcbcf8fb953c96
base=$(nix-prefetch-url --type sha512 --print-path "$url" "$sha512" | tail -n 1)
[[ -f $base && $base == /nix/store/* ]]

work=$(mktemp -d /tmp/zfsui-lab.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
cp "$(dirname "$0")/guest.sh" "$work/user-data"
cd "$work"
printf 'instance-id: zfsui-lab\nlocal-hostname: zfsui-lab\n' >meta-data
xorriso -as mkisofs -quiet -V cidata -J -r -o seed.iso user-data meta-data >&2
qemu-img create -q -f qcow2 -F qcow2 -b "$base" system.qcow2 12G
qemu-img create -q -f qcow2 pool.qcow2 1G

# No host mounts, port forwards or caller-supplied drive paths.
echo 'Booting Debian and building OpenZFS in the guest…' >&2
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
if ! jq -e 'all(.baseline[], .empty[], .healthy[]; .exit == 0)' report.json >/dev/null; then
    echo 'At least one unprivileged probe failed. Check the report before using the output.' >&2
    exit 1
fi
