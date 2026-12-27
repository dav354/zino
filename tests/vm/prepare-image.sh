#!/bin/bash
set -euo pipefail

# Installs everything the scenarios need. capture.py keeps the resulting disk.
[[ $(</sys/class/dmi/id/product_serial) == zino-lab ]]
[[ -c /dev/virtio-ports/org.zino.progress && -c /dev/virtio-ports/org.zino.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zino.progress 2>&1
trap 'echo "Image preparation failed at line $LINENO"' ERR
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
printf 'deb https://deb.debian.org/debian trixie contrib\n' >/etc/apt/sources.list.d/zfs.list
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends "linux-headers-$(uname -r)" zfs-dkms zfsutils-linux zfs-zed smartmontools \
    jq python3 socat strace sudo dmsetup openssh-client openssh-server pamtester rsync acl samba smbclient avahi-daemon nfs-kernel-server cron sanoid cargo-web rustc-web libpam0g-dev
apt-get clean
# Only the scenarios about shares start them.
systemctl disable smbd nmbd nfs-server avahi-daemon.service avahi-daemon.socket
# Only the scenario about schedules starts them.
systemctl disable cron.service sanoid.timer
# Scenarios load the module themselves, with their own parameters.
modinfo zfs >/dev/null
systemctl mask zfs-load-module.service
# Nothing may install or upgrade packages while a scenario runs.
systemctl list-timers --all --no-pager
systemctl mask apt-daily.timer apt-daily-upgrade.timer
# On the full hour this one disables itself and so changes /etc.
systemctl mask apt-listchanges.timer
packages=$(dpkg-query -W -f '${Package} ${Version}\n' zfs-dkms zfsutils-linux cargo-web rustc-web sudo systemd)
# The next boot is a first boot again and runs the scenario's user data.
cloud-init clean --logs --machine-id
sync
jq -n --arg kernel "$(uname -r)" --arg packages "$packages" \
    '{prepared: true, kernel: $kernel, packages: ($packages | split("\n"))}' >/dev/virtio-ports/org.zino.report
