# shellcheck shell=bash
# Start of every native probe. The arguments name the disks it erases, such as vdb=pool.
# Never touch storage or accounts outside the disposable guest.
set -euo pipefail
[[ $(</sys/class/dmi/id/product_serial) == zino-lab ]]
[[ -c /dev/virtio-ports/org.zino.progress && -c /dev/virtio-ports/org.zino.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zino.progress 2>&1
trap 'echo "Guest setup failed at line $LINENO"' ERR
for disk in "$@"; do
    [[ $(<"/sys/block/${disk%=*}/serial") == "zino-${disk#*=}" ]]
done
export LC_ALL=C
if (($#)); then
    modprobe zfs
    udevadm settle
fi
cd "$(mktemp -d)"

# probe NAME USER ARGV...: adds the exit code and both streams to the file `probes`.
# Scripts that observe something else define their own.
probe() {
    local name=$1 user=$2 rc=0
    shift 2
    local run=(env -i LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin)
    if [[ $user == alice ]]; then
        run=(setpriv --reuid=alice --regid=alice --init-groups "${run[@]}")
    fi
    echo "Probe: $name as $user"
    timeout "${limit:-30}" "${run[@]}" "$@" <"${stdin:-/dev/null}" >out 2>err || rc=$?
    jq -nc --arg name "$name" --arg user "$user" --argjson rc "$rc" --rawfile out out --rawfile err err \
        --args '{name: $name, user: $user, argv: $ARGS.positional, exit: $rc, stdout: $out, stderr: $err}' -- "$@" >>probes
}
