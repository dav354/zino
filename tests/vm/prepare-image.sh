#!/bin/bash
set -euo pipefail

# Installs everything the scenarios need. capture.py keeps the resulting disk.
[[ $(</sys/class/dmi/id/product_serial) == zino-lab ]]
[[ -c /dev/virtio-ports/org.zino.progress && -c /dev/virtio-ports/org.zino.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zino.progress 2>&1
trap 'echo "Image preparation failed at line $LINENO"' ERR
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
system=$(</run/zino-system)
case $system in
debian)
    printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
    kernel=("linux-headers-$(uname -r)" zfs-dkms) rust=(cargo-web rustc-web)
    ;;
ubuntu)
    # Its kernel brings the module.
    kernel=() rust=(cargo rustc)
    ;;
pve | pbs)
    apt-get update -o APT::Update::Error-Mode=any
    apt-get install -y --no-install-recommends curl
    keyring=/usr/share/keyrings/proxmox-archive-keyring.gpg
    curl -fsSo $keyring https://enterprise.proxmox.com/debian/proxmox-archive-keyring-trixie.gpg
    # apt checks the packages with this key, so plain HTTP is enough.
    echo "136673be77aba35dcce385b28737689ad64fd785a797e57897589aed08db6e45  $keyring" | sha256sum -c
    echo "deb [signed-by=$keyring] http://download.proxmox.com/debian/$system trixie $system-no-subscription" >"/etc/apt/sources.list.d/$system.list"
    kernel=(proxmox-default-kernel) rust=(cargo-web rustc-web)
    # Its server brings its own units, accounts and timers.
    if [[ $system == pbs ]]; then kernel+=(proxmox-backup-server); fi
    ;;
*)
    echo "Unknown system $system"
    false
    ;;
esac
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "${kernel[@]}" zfsutils-linux zfs-zed smartmontools \
    jq python3 socat strace sudo dmsetup openssh-client openssh-server pamtester rsync acl samba smbclient avahi-daemon nfs-kernel-server cron sanoid "${rust[@]}" libpam0g-dev
apt-get clean
# Only the scenarios about shares start them.
systemctl disable smbd nmbd nfs-server avahi-daemon.service avahi-daemon.socket
# Only the scenario about schedules starts them.
systemctl disable cron.service sanoid.timer
release=$(uname -r)
if [[ $system == pve || $system == pbs ]]; then
    # The next boot must take the new kernel.
    release=$(basename /lib/modules/*-pve)
    apt-get purge -y 'linux-image-*'
    update-grub
fi
# Scenarios load the module and set its parameters themselves.
modinfo -k "$release" zfs >/dev/null
systemctl mask zfs-load-module.service
# Nothing may install or upgrade packages while a scenario runs.
systemctl list-timers --all --no-pager
systemctl mask apt-daily.timer apt-daily-upgrade.timer
# On the full hour this one disables itself and so changes /etc.
systemctl mask apt-listchanges.timer
packages=$(dpkg-query -W -f '${Package} ${Version}\n' "${kernel[@]}" zfsutils-linux "${rust[@]}" sudo systemd)
# The next boot is a first boot again and runs the scenario's user data.
cloud-init clean --logs --machine-id
sync
jq -n --arg kernel "$release" --arg packages "$packages" \
    '{prepared: true, kernel: $kernel, packages: ($packages | split("\n"))}' >/dev/virtio-ports/org.zino.report
