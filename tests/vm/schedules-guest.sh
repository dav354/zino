#!/bin/bash
set -euo pipefail

# shellcheck source=/dev/null # Missing outside the lab guest, so the script ends here.
. /run/zino-lab.sh vdb=pool
useradd --create-home --shell /bin/bash alice
unit=/etc/systemd/system

zpool create tank /dev/vdb
zfs create tank/media
zfs create 'tank/with space'
truncate -s 128M /var/tmp/big
zpool create 'big b' /var/tmp/big
zfs set org.debian:periodic-trim=enable tank
zfs set org.debian:periodic-scrub=disable 'big b'
zfs set com.sun:auto-snapshot=false tank/media

# Timers of OpenZFS, one for a pool that is gone, one off again, and one of the operator.
systemctl enable --now zfs-scrub-monthly@tank.timer zfs-scrub-weekly@gone.timer
systemctl enable --now zfs-trim-weekly@tank.timer
systemctl disable --now zfs-trim-weekly@tank.timer
printf '[Timer]\nOnCalendar=Sat 03:00\nPersistent=true\nUnit=zfs-trim@tank.service\n[Install]\nWantedBy=timers.target\n' \
    >"$unit/nightly.timer"
mkdir "$unit/zfs-scrub-monthly@tank.timer.d"
printf '[Timer]\nOnCalendar=\nOnCalendar=*-*-15 04:00\n' >"$unit/zfs-scrub-monthly@tank.timer.d/override.conf"
systemctl daemon-reload
systemctl enable --now nightly.timer
systemctl start zfs-scrub@tank.service
systemctl start zfs-scrub@gone.service
for _ in {1..50}; do
    [[ $(systemctl is-active zfs-scrub@tank.service zfs-scrub@gone.service | xargs) == 'inactive failed' ]] && break
    sleep 0.2
done

mkdir -p /etc/sanoid
cat >/etc/sanoid/sanoid.conf <<-'EOF'
	# [tank/commented]
	[tank/media]
	  use_template = production
	  recursive = yes
	[tank/with space]
	hourly=1
	[template_production]
	hourly = 36
EOF
systemctl enable --now sanoid.timer cron.service
# Waits for the run that the timer has started.
systemctl start sanoid.service
sed -i 's#^DEVICESCAN.*#& -s (S/../.././02|L/../../6/03)#' /etc/smartd.conf
# Only Ubuntu packages this tool. These are two of its files.
path=/etc/cron.d/zfs-auto-snapshot
[[ -e $path ]] || printf '*/15 * * * * root which zfs-auto-snapshot > /dev/null || exit 0 ; zfs-auto-snapshot --quiet --syslog --label=frequent --keep=4 //\n' >$path
path=/etc/cron.daily/zfs-auto-snapshot
[[ -e $path ]] || printf '#!/bin/sh\n# Only call zfs-auto-snapshot if it is available\nwhich zfs-auto-snapshot > /dev/null || exit 0\nexec zfs-auto-snapshot --quiet --syslog --label=daily --keep=31 //\n' >$path
chmod 755 $path

: >probes
timers=Id,LoadState,ActiveState,UnitFileState,Unit,TimersCalendar,TimersMonotonic
services=Result,ExecMainStartTimestamp,ConditionResult,ConditionTimestamp
probe units alice systemctl show --all --no-pager --timestamp=unix "--property=$timers,$services" -- \
    '*.timer' 'zfs-scrub@*.service' 'zfs-trim@*.service' sanoid.service cron.service smartmontools.service
probe times alice systemctl list-timers --all --no-pager --output=json
probe properties alice zfs get -jp -t filesystem,volume \
    org.debian:periodic-scrub,org.debian:periodic-trim,com.sun:auto-snapshot,com.sun:auto-snapshot:frequent,com.sun:auto-snapshot:hourly,com.sun:auto-snapshot:daily,com.sun:auto-snapshot:weekly,com.sun:auto-snapshot:monthly
: >files
# shellcheck disable=SC2016 # jq expands them
for path in /etc/cron.d/zfsutils-linux /etc/cron.d/zfs-auto-snapshot /etc/cron.{hourly,daily,weekly,monthly}/zfs-auto-snapshot \
    /etc/sanoid/sanoid.conf /usr/share/sanoid/sanoid.defaults.conf /etc/smartd.conf; do
    [[ ! -e $path ]] || setpriv --reuid=alice --regid=alice --init-groups jq -nc --arg path "$path" --rawfile text "$path" \
        '{path: $path, text: $text}' >>files
done
jq -n --arg systemd "$(systemctl --version | head -1)" --arg zfs "$(zfs version | tr '\n' ' ')" --argjson at "$(date +%s)" \
    --slurpfile files files --slurpfile probes probes \
    '{systemd: $systemd, zfs: $zfs, at: $at, files: $files, probes: $probes}' >/dev/virtio-ports/org.zino.report
