#!/usr/bin/env bash
# Run Keycloak behind the proxy of the lab: keycloak.sh WORK.
set -euo pipefail

work=$1
here=$(cd "$(dirname "$0")" && pwd)
home=$work/keycloak
if [[ ! -d $home ]]; then
    # The package is read-only, so a home of our own links what does not change.
    store=$(dirname "$(dirname "$(readlink -f "$(command -v kc.sh)")")")
    mkdir -p "$home/data/import" "$home/conf"
    for dir in lib providers themes; do ln -s "$store/$dir" "$home/$dir"; done
    cp "$store/conf/keycloak.conf" "$home/conf/"
    jq --rawfile secret "$work/credentials/oidc" --rawfile redirect "$work/redirect" \
        --rawfile chief "$work/chief.password" --rawfile viewer "$work/viewer.password" \
        --rawfile stranger "$work/stranger.password" --rawfile outsider "$work/outsider.password" '
        (.clients[0].secret = $secret | .clients[0].redirectUris = [$redirect | rtrimstr("\n")]) |
        .users |= map(. + {enabled: true, emailVerified: true, firstName: .username,
            lastName: "Lab", credentials: [{type: "password", temporary: false,
                value: {$chief, $viewer, $stranger, $outsider}[.username]}]})
        ' "$here/realm.json" >"$home/data/import/realm.json"
fi
KC_HOME_DIR=$home KC_CONF_DIR=$home/conf exec kc.sh start --optimized \
    --http-enabled=true --http-host=127.0.0.1 --http-port="$(<"$work/provider.port")" \
    --hostname="$(<"$work/origin")" --proxy-headers=xforwarded --import-realm
