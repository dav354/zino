#!/usr/bin/env bash
# Isolated OIDC trial: Keycloak, the test-only client and Chromium on loopback.
# Every credential is generated here, lives only in a temporary directory and
# is removed on exit. Run as a regular user in `nix develop .#lab`; extra
# arguments go to Playwright, e.g. `--grep outage`.
set -euo pipefail

((EUID != 0)) || {
    echo 'Run as a regular user.' >&2; exit 1
}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
work=$(mktemp -d /tmp/zino-oidc.XXXXXXXX)
client=
# Clean up even when a step fails; `set -e` must not stop the trap halfway.
# shellcheck disable=SC2329 # called by the trap
cleanup() {
    set +e
    if [[ -n $client ]]; then
        kill "$client" 2>/dev/null
        wait "$client" 2>/dev/null
    fi
    bash "$here/provider.sh" stop "$work"
    rm -rf -- "$work"
    if [[ -e $work ]] || pgrep -f "kc.home.dir=$work" >/dev/null; then
        echo "Cleanup left $work or a Keycloak process behind." >&2
        exit 1
    fi
    echo 'Lab removed: no temporary directory or provider process left.' >&2
}
trap cleanup EXIT

free_port() {
    local port
    while :; do
        port=$((20000 + RANDOM % 20000))
        (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null || {
            echo "$port"; return
        }
    done
}
secret() { od -An -N24 -tx1 /dev/urandom | tr -d ' \n'; }

free_port >"$work/provider.port"
lab_port=$(free_port)
echo "http://127.0.0.1:$(<"$work/provider.port")/realms/lab" >"$work/issuer"
secret >"$work/client.secret"
for user in viewer stranger outsider; do secret >"$work/$user.password"; done
jq --arg secret "$(<"$work/client.secret")" --arg redirect "http://127.0.0.1:$lab_port/callback" \
    --rawfile viewer "$work/viewer.password" --rawfile stranger "$work/stranger.password" \
    --rawfile outsider "$work/outsider.password" '
    (.clients[0].secret = $secret | .clients[0].redirectUris = [$redirect]) |
    .users |= map(. + {enabled: true, emailVerified: true, firstName: .username, lastName: "Lab",
        credentials: [{type: "password", temporary: false,
            value: {viewer: $viewer, stranger: $stranger, outsider: $outsider}[.username]}]})
    ' "$here/realm.json" >"$work/realm.json"

echo 'Starting Keycloak…' >&2
bash "$here/provider.sh" start "$work"
cargo build --locked --quiet --manifest-path "$repo/tests/oidc/client/Cargo.toml"
LAB_PORT=$lab_port LAB_ISSUER=$(<"$work/issuer") LAB_CLIENT_ID=zino-lab \
    LAB_SECRET_FILE=$work/client.secret LAB_SESSION_SECS=45 \
    "$repo/tests/oidc/client/target/debug/oidc-lab" 2>>"$work/client.log" &
client=$!
for _ in {1..50}; do
    (exec 3<>"/dev/tcp/127.0.0.1/$lab_port") 2>/dev/null && break
    sleep 0.2
done

status=0
OIDC_WORK=$work OIDC_URL=http://127.0.0.1:$lab_port OIDC_PROVIDER=$here/provider.sh \
    playwright test --config "$here/playwright.config.js" "$@" >"$work/playwright.log" 2>&1 || status=$?

# Nothing we print or keep may contain a credential or a JWT.
leaked=false
for file in client.secret viewer.password stranger.password outsider.password; do
    grep -qF -- "$(<"$work/$file")" "$work/playwright.log" "$work/client.log" && leaked=true
done
grep -q 'eyJ' "$work/playwright.log" "$work/client.log" && leaked=true
echo "credentials in retained output: $leaked"
$leaked && exit 1
cat "$work/playwright.log"
echo '--- client log' && cat "$work/client.log"
exit "$status"
