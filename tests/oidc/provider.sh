#!/usr/bin/env bash
# Start or stop the lab's Keycloak in WORK: provider.sh start|stop WORK.
# Keycloak's prebuilt store package is read-only, so its home links lib,
# providers and themes and keeps conf and data in WORK.
set -euo pipefail

action=$1 work=$2
home=$work/keycloak
case $action in
    start)
        store=$(dirname "$(dirname "$(readlink -f "$(command -v kc.sh)")")")
        if [[ ! -d $home ]]; then
            mkdir -p "$home/data/import" "$home/conf"
            for dir in lib providers themes; do ln -s "$store/$dir" "$home/$dir"; done
            cp "$store/conf/keycloak.conf" "$home/conf/"
            cp "$work/realm.json" "$home/data/import/"
        fi
        KC_HOME_DIR=$home KC_CONF_DIR=$home/conf setsid kc.sh start --optimized \
            --http-enabled=true --http-host=127.0.0.1 --http-port="$(<"$work/provider.port")" \
            --hostname-strict=false --import-realm >>"$work/provider.log" 2>&1 &
        echo $! >"$work/provider.pid"
        for _ in {1..120}; do
            curl -sf "$(<"$work/issuer")/.well-known/openid-configuration" >/dev/null && exit 0
            sleep 1
        done
        echo 'Keycloak did not become ready.' >&2
        exit 1
        ;;
    stop)
        [[ -f $work/provider.pid ]] || exit 0
        pid=$(<"$work/provider.pid")
        # setsid made the wrapper a group leader; stop the JVM with it.
        kill -TERM -- "-$pid" 2>/dev/null || true
        for _ in {1..60}; do
            kill -0 -- "-$pid" 2>/dev/null || break
            sleep 0.5
        done
        kill -KILL -- "-$pid" 2>/dev/null || true
        rm -f "$work/provider.pid"
        ;;
    *) exit 2 ;;
esac
