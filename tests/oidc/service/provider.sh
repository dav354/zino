#!/usr/bin/env bash
# Start or stop the provider of the lab in WORK: provider.sh start|stop WORK.
set -euo pipefail

action=$1 work=$2
here=$(cd "$(dirname "$0")" && pwd)
case $action in
start)
    setsid bash "$here/$(<"$work/kind").sh" "$work" >>"$work/provider.log" 2>&1 &
    echo $! >"$work/provider.pid"
    for _ in {1..120}; do
        curl -sf "http://127.0.0.1:$(<"$work/provider.port")/$(<"$work/ready")" >/dev/null && exit 0
        sleep 1
    done
    echo 'The provider did not become ready.' >&2
    tail -n 20 "$work/provider.log" >&2
    exit 1
    ;;
stop)
    [[ -f $work/provider.pid ]] || exit 0
    pid=$(<"$work/provider.pid")
    # setsid made it a group leader; stop its children with it.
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
