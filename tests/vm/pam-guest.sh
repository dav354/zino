#!/bin/bash
set -euo pipefail

# Never create accounts outside the disposable guest.
[[ $(< /sys/class/dmi/id/product_serial) == zfsui-lab ]]
[[ -c /dev/virtio-ports/org.zfsui.progress && -c /dev/virtio-ports/org.zfsui.report ]]
trap 'systemctl --no-block poweroff' EXIT
exec >/dev/virtio-ports/org.zfsui.progress 2>&1
trap 'echo "Guest setup failed at line $LINENO"' ERR
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
apt-get update -o APT::Update::Error-Mode=any
apt-get install -y --no-install-recommends pamtester jq cargo-web rustc-web libpam0g-dev
systemctl is-active --quiet systemd-user-sessions.service

# Generated in the guest, never written to the report.
declare -A secret
for user in alice bob locked expired stale; do
    useradd --create-home --shell /bin/bash "$user"
    secret[$user]=$(od -An -N18 -tx1 /dev/urandom | tr -d ' \n')
    printf '%s:%s\n' "$user" "${secret[$user]}" | chpasswd
done
usermod --lock locked
chage --expiredate 1 expired
chage --lastday 0 stale

# caller target password operation...
probe() {
    local service=$1 caller=$2 target=$3 password=$4 rc=0
    shift 4
    local input=${secret[$target]}
    [[ $password == correct ]] || input=wrong-$input
    printf '%s\n' "$input" | runuser -u "$caller" -- pamtester "$service" "$target" "$@" >out 2>err || rc=$?
    jq -n --arg service "$service" --arg caller "$caller" --arg target "$target" --arg password "$password" \
        --rawfile stderr err --argjson rc "$rc" --args \
        '{service: $service, caller: $caller, target: $target, password: $password, operations: $ARGS.positional, exit: $rc, stderr: $stderr}' -- "$@"
}

cd "$(mktemp -d)"
for service in login other; do
    probe "$service" alice alice correct authenticate acct_mgmt
    probe "$service" alice alice wrong authenticate
    probe "$service" alice bob correct authenticate
    probe "$service" locked locked correct authenticate acct_mgmt
    probe "$service" expired expired correct authenticate acct_mgmt
    probe "$service" stale stale correct authenticate acct_mgmt
done >probes

# Build the binding offline with rustc-web from Debian main (ADR 0015).
mkdir -p /mnt/seed /opt/zfsui
mount -o ro /dev/disk/by-label/cidata /mnt/seed
tar -C /opt/zfsui -xf /mnt/seed/src.tar
(cd /opt/zfsui && cargo build --offline --locked --release --example pam-check --example access-check)
install -m 0755 /opt/zfsui/target/release/examples/pam-check /usr/local/bin/zfsui-pam-check
install -m 0755 /opt/zfsui/target/release/examples/access-check /usr/local/bin/zfsui-access-check

# caller password expected-prefix
probe_binding() {
    local caller=$1 password=$2 expected=$3 input output
    case $password in
        correct) input=${secret[$caller]} ;;
        wrong) input=wrong-${secret[$caller]} ;;
        empty) input= ;;
    esac
    output=$(printf '%s\n' "$input" | runuser -u "$caller" -- /usr/local/bin/zfsui-pam-check 2>&1 || true)
    jq -n --arg caller "$caller" --arg password "$password" --arg expected "$expected" --arg output "$output" \
        '{caller: $caller, password: $password, expected: $expected, output: $output}'
}

{
    probe_binding alice correct ok
    probe_binding alice wrong Denied
    probe_binding alice empty Rejected
    probe_binding locked correct Denied
    probe_binding expired correct Denied
    probe_binding stale correct Denied
    touch /etc/nologin
    probe_binding alice correct Denied
    rm /etc/nologin
    jq -n --arg output "$(printf 'x\n' | /usr/local/bin/zfsui-pam-check 2>&1 || true)" \
        '{caller: "root", password: "any", expected: "account:Root", output: $output}'
} >binding.json

# Keep the unavailable stack private to the failing probe, including its mount table.
printf '%s\n' 'auth required pam_debug.so auth=authinfo_unavail' 'account required pam_deny.so' >unavailable
probe_access() {
    local caller=$1 scenario=$2
    local -a command=(setpriv --reuid="$caller" --regid="$caller" --init-groups /usr/local/bin/zfsui-access-check "$scenario")
    if [[ $scenario == unavailable ]]; then
        command=(unshare --mount --propagation private sh -ec '
            mount --bind unavailable /etc/pam.d/login
            exec "$@"
        ' sh "${command[@]}")
    fi
    echo "Checking HTTP access: $caller $scenario" >&2
    printf '%s\n' "${secret[$caller]}" | "${command[@]}" >result 2>>access.log
    [[ $(<result) == ok ]]
    jq -n --arg caller "$caller" --arg scenario "$scenario" '{caller: $caller, scenario: $scenario}'
}
{
    probe_access locked denied
    probe_access expired denied
    probe_access stale denied
    probe_access alice unavailable
    probe_access alice idle
    probe_access alice lifetime
    probe_access alice logout
} >access.json

journalctl --sync
journalctl --no-pager -o cat >journal
# Never forward a report if a password appears in the captured output.
if grep -Ff <(printf '%s\n' "${secret[@]}") journal probes binding.json access.log access.json >/dev/null; then
    echo 'Credential found in guest diagnostics.' >&2
    exit 1
elif [[ $? != 1 ]]; then
    exit 1
fi
chkpwd=$(stat -c '%A %U %G' /usr/sbin/unix_chkpwd)
jq -n --arg pam "$(dpkg-query -W -f '${Version}' libpam-modules)" --arg chkpwd "$chkpwd" \
    --rawfile login /etc/pam.d/login --rawfile other /etc/pam.d/other \
    --rawfile auth /etc/pam.d/common-auth --rawfile account /etc/pam.d/common-account \
    --slurpfile probes probes --slurpfile binding binding.json --slurpfile access access.json \
    --arg rustc "$(rustc --version)" \
    '{libpam_modules: $pam, unix_chkpwd: $chkpwd, secrets_in_journal: false, probes: $probes,
      rustc: $rustc, binding: $binding, access: $access,
      pam_d: {login: $login, other: $other, "common-auth": $auth, "common-account": $account}}' \
    >/dev/virtio-ports/org.zfsui.report
