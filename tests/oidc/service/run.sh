#!/usr/bin/env bash
# Sign in to Zino through a real provider on loopback: run.sh keycloak|authelia [PLAYWRIGHT…].
# Every credential is generated here, lives only in a temporary directory and is removed on exit.
# Run as a regular user in `nix develop .#lab`.
set -euo pipefail

((EUID != 0)) || {
    echo 'Run as a regular user.' >&2; exit 1
}
kind=${1:-}
case $kind in
keycloak | authelia) shift ;;
*)
    echo 'Usage: run.sh keycloak|authelia [PLAYWRIGHT…]' >&2
    exit 2
    ;;
esac
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
work=$(mktemp -d /tmp/zino-oidc.XXXXXXXX)
running=()
# shellcheck disable=SC2329 # called by the trap
cleanup() {
    set +e
    for pid in "${running[@]}"; do
        kill "$pid" 2>/dev/null
        wait "$pid" 2>/dev/null
    done
    bash "$here/provider.sh" stop "$work"
    rm -rf -- "$work"
    [[ ! -e $work ]] || {
        echo "Cleanup left $work behind." >&2; exit 1
    }
}
trap cleanup EXIT

free_port() {
    local port
    while :; do
        port=$((20000 + RANDOM % 12000))
        (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null || {
            echo "$port"; return
        }
    done
}
secret() { od -An -N24 -tx1 /dev/urandom | tr -d ' \n'; }
answers() {
    for _ in {1..100}; do
        (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null && return
        sleep 0.2
    done
    echo "Nothing answers on port $1." >&2
    return 1
}

umask 077
free_port >"$work/provider.port"
proxy=$(free_port)
port=${ZINO_NAS_PORT:-$(free_port)}
case $kind in
keycloak)
    issuer=https://127.0.0.1:$proxy/realms/lab
    echo realms/lab/.well-known/openid-configuration >"$work/ready"
    # Its client adds the groups to every token and knows no scope for them.
    scopes='"openid", "profile"'
    ;;
authelia)
    issuer=https://127.0.0.1:$proxy
    echo api/health >"$work/ready"
    scopes='"openid", "profile", "groups"'
    ;;
esac
echo "$kind" >"$work/kind"
echo "https://127.0.0.1:$proxy" >"$work/origin"
echo "$issuer" >"$work/issuer"
echo "http://localhost:$port/login/$kind/callback" >"$work/redirect"
mkdir "$work/credentials"
secret >"$work/credentials/oidc"
for user in chief viewer stranger outsider; do secret >"$work/$user.password"; done

# The service only speaks TLS, so the provider gets a certificate of this run.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj '/CN=Zino lab' \
    -addext 'subjectAltName=IP:127.0.0.1' -keyout "$work/tls.key" -out "$work/tls.crt" 2>/dev/null
curl=$(command -v curl)
printf '#!%s\nCURL_CA_BUNDLE=%s exec %s "$@"\n' "$BASH" "$work/tls.crt" "$curl" >"$work/curl"
chmod 700 "$work/curl"

cat >"$work/config.toml" <<END
[sign_in]
linux_accounts = false

[oidc.$kind]
name = "The lab"
issuer = "$issuer"
client_id = "zino"
client_secret = "credential:oidc"
scopes = [$scopes]
administrators = ["nas-admins"]
viewers = ["nas-viewers"]
END

echo "Starting ${kind}…" >&2
bash "$here/provider.sh" start "$work"
node "$here/proxy.js" "$work" "$proxy" 2>"$work/proxy.log" &
running+=($!)
answers "$proxy"
cargo build --locked --quiet --manifest-path "$repo/Cargo.toml" -p zino --example nas
"${CARGO_TARGET_DIR:-$repo/target}/debug/examples/nas" "$port" service "$work" \
    >"$work/service.log" 2>&1 &
running+=($!)
answers "$port"

status=0
OIDC_WORK=$work OIDC_KIND=$kind OIDC_URL=http://localhost:$port OIDC_PROVIDER=$here/provider.sh \
    playwright test --config "$here/playwright.config.js" "$@" >"$work/playwright.log" 2>&1 || status=$?

# Nothing we print or keep may contain a credential or a token.
leaked=false
for file in credentials/oidc chief.password viewer.password stranger.password outsider.password; do
    grep -qF -- "$(<"$work/$file")" "$work"/{playwright,service}.log && leaked=true
done
grep -q 'eyJ' "$work"/{playwright,service}.log && leaked=true
echo "credentials in retained output: $leaked"
$leaked && exit 1
cat "$work/playwright.log"
echo '--- log of the service' && cat "$work/service.log"
echo '--- log of the proxy' && cat "$work/proxy.log"
if ((status)); then echo '--- log of the provider' && tail -n 20 "$work/provider.log"; fi
exit "$status"
