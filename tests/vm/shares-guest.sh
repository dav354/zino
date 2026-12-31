#!/bin/bash
set -euo pipefail

# shellcheck source=/dev/null # Missing outside the lab guest, so the script ends here.
. /run/zino-lab.sh vdb=pool
useradd --create-home --shell /bin/bash alice

zfs=/usr/sbin/zfs
zpool create -m /srv tank /dev/vdb
for name in media docs native both; do zfs create "tank/$name"; done
zfs create -o canmount=off -o mountpoint=/export tank/group
zfs create -o mountpoint='/srv/with space' tank/space
# The key stays in guest RAM, outside the probed properties.
key=$(mktemp /run/zino-key.XXXXXXXX)
head -c 32 /dev/urandom >"$key"
zfs create -o encryption=on -o keyformat=raw -o keylocation="file://$key" tank/locked
rm -- "$key"

# What Zino reads, as the account that runs it.
read_all() {
    probe "$1-exports" alice /usr/bin/cat /etc/exports
    probe "$1-zfs-exports" alice /usr/bin/cat /etc/exports.d/zfs.exports
    probe "$1-zino-exports" alice /usr/bin/cat /etc/exports.d/zino.exports
    probe "$1-active" alice /usr/bin/cat /var/lib/nfs/etab
    probe "$1-nfsd" alice /usr/bin/cat /proc/net/rpc/nfsd
    probe "$1-samba" alice /usr/bin/testparm -s
    probe "$1-zino-samba" alice /usr/bin/cat /etc/samba/zino.conf
    probe "$1-smbd" alice /usr/bin/test -e /run/samba/smbd.pid
    probe "$1-datasets" alice "$zfs" list -jp -t filesystem,volume -o name,guid,type,used,available,referenced,mounted,mountpoint,volsize
    probe "$1-sharing" alice "$zfs" get -jp -t filesystem guid,canmount,sharenfs,sharesmb,setuid,devices
}

probe programs alice /usr/bin/ls /usr/sbin/smbd /usr/sbin/exportfs
probe exports-root alice /usr/sbin/exportfs -s
cat >/etc/exports <<'END'
# By hand
"/srv/with space" *(ro,no_subtree_check)
/srv/both 10.0.0.0/8(rw,no_subtree_check)
END
# Debian's package does not create it.
mkdir -p /etc/exports.d
cat >/etc/exports.d/zino.exports <<'END'
# Written by Zino. It does not touch this file after a change by hand.
/srv/both 10.0.0.0/8(ro,sync,root_squash,sec=sys,no_subtree_check,mountpoint)
/srv/media 10.20.0.0/24(ro,sync,root_squash,sec=sys,no_subtree_check,mountpoint) 10.99.0.0/16(rw,sync,root_squash,sec=sys,no_subtree_check,mountpoint)
END
printf '[byhand]\n   path = /srv/media\n   guest ok = yes\ninclude = /etc/samba/zino.conf\n' >>/etc/samba/smb.conf
cat >/etc/samba/zino.conf <<'END'
[docs]
   path = /srv/docs
   read only = yes
   valid users = alice @users
   write list = alice
   root preexec = /usr/bin/mountpoint -q /srv/docs
   root preexec close = yes
END
systemctl start nfs-server smbd
zfs set sharenfs=ro=@10.20.0.0/24 tank/native
zfs set sharesmb=on tank/native
zfs set sharenfs=on tank/locked
read_all running

# With `sharenfs`, unmounting reloads every saved export and drops the others, so it comes first.
zfs unmount tank/locked
zfs unload-key tank/locked
# Saved without a reload, and offered without a file.
echo '/srv/docs 10.1.1.1(ro,no_subtree_check)' >>/etc/exports
# It exports this and still fails, because /srv/both has two entries.
exportfs -o rw,no_subtree_check 10.2.2.2:/srv/docs || true
read_all drifted

systemctl stop smbd nfs-server
read_all stopped

jq -n --arg kernel "$(uname -r)" --arg zfs "$(zfs version | tr '\n' ' ')" --arg samba "$(smbd --version)" \
    --arg nfs "$(dpkg-query -W -f '${Version}' nfs-kernel-server)" --slurpfile probes probes \
    '{kernel: $kernel, zfs: $zfs, samba: $samba, nfs: $nfs, probes: $probes}' \
    >/dev/virtio-ports/org.zino.report
