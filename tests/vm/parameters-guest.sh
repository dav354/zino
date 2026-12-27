#!/bin/bash
set -euo pipefail

# shellcheck source=/dev/null # Missing outside the lab guest, so the script ends here.
. /run/zino-lab.sh vdb=pool
useradd --create-home --shell /bin/bash alice

parameters=/sys/module/zfs/parameters
# One parameter per line of `values`, as alice reads them.
# shellcheck disable=SC2016 # expanded by the reader's shell
setpriv --reuid=alice --regid=alice --init-groups /bin/bash -c 'cd "$1" && for name in *; do
    jq -nc --arg name "$name" --arg mode "$(stat -c %a "$name")" --rawfile value "$name" \
        "{name: \$name, mode: \$mode, value: \$value}"
done' reader "$parameters" >values

# Two files of the operator, one that hides another, and one that is no configuration.
echo '# options zfs zfs_txg_timeout=9' >/etc/modprobe.d/zfs.conf
echo 'options zfs zfs_txg_timeout=10 zfs_arc_max=536870912' >>/etc/modprobe.d/zfs.conf
printf '\toptions\tzfs \\\n  zfs_txg_timeout=11   zio_taskq_read="fixed,1,6 null scale null"\n' >/etc/modprobe.d/zfs-more.conf
echo 'options zfs "zio_taskq_write=batch,30,3 null scale null" zfs-prefetch-disable=1' >/etc/modprobe.d/zfs-most.conf
echo 'options zfs spa_slop_shift=6' >/usr/lib/modprobe.d/zfs-more.conf
echo 'options zfs spa_slop_shift=7' >/etc/modprobe.d/zfs.conf.bak
echo 'options spl spl_taskq_thread_dynamic=1' >/etc/modprobe.d/spl.conf

: >files
for dir in /etc /run /usr/local/lib /usr/lib; do
    for file in "$dir"/modprobe.d/*; do
        [[ -f $file ]] || continue
        jq -nc --arg path "$file" --rawfile text "$file" '{path: $path, text: $text}' >>files
    done
done

: >probes
probe meaning alice modinfo -p zfs
probe types alice modinfo -F parmtype zfs
probe limits alice grep -E '^(c|c_min|c_max) ' /proc/spl/kstat/zfs/arcstats
probe effective alice modprobe -D zfs
probe effective-root root modprobe -D zfs
probe configuration alice sh -c "modprobe -c | grep '^options zfs'; modprobe -c | wc -c"
jq -n --arg kernel "$(uname -r)" --arg zfs "$(zfs version | tr '\n' ' ')" --rawfile cmdline /proc/cmdline \
    --slurpfile parameters values --slurpfile files files --slurpfile probes probes \
    '{kernel: $kernel, zfs: $zfs, cmdline: $cmdline, parameters: $parameters, files: $files, probes: $probes}' \
    >/dev/virtio-ports/org.zino.report
