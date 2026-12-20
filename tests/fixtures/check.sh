#!/usr/bin/env bash
set -euo pipefail

trap 'echo "Fixture check failed at line $LINENO" >&2' ERR
cd "$(dirname "$0")/debian-13/openzfs-2.3.9"
# Preserve the distinction between absent fixtures and a successful zero-byte listing.
if [[ ! -f empty-list.stdout || -s empty-list.stdout ]]; then
    echo 'Expected a zero-byte empty-list.stdout fixture' >&2
    exit 1
fi
jq -e '.output_version.command == "zpool status" and .pools == {}' empty-status.json >/dev/null
jq -se '
    .[0].pools.tank as $list | .[1].pools.tank as $status |
    length == 2 and .[0].output_version.command == "zpool list" and
    .[1].output_version.command == "zpool status" and
    $list.name == "tank" and $status.name == $list.name and
    ($list.pool_guid | test("^[0-9]+$")) and $status.pool_guid == $list.pool_guid and
    $list.properties.health.value == "ONLINE" and $status.state == "ONLINE" and
    ($list.properties | (.size.value | tonumber) == ((.allocated.value | tonumber) + (.free.value | tonumber)))
' healthy-list.json healthy-status.json >/dev/null
jq -L ../.. -se --slurpfile unsupported ../../synthetic/unsupported-get.json \
    -f ../../synthetic/check.jq probes.json inventory-list.json inventory-status.json \
    inventory-features.json inventory-datasets.json inventory-properties.json >/dev/null
jq -L ../.. -e 'include "tasks"; check_tasks' tasks.json >/dev/null
jq -L ../.. -e 'include "metrics"; check_metrics' metrics.json >/dev/null
jq -L ../.. -e 'include "helper"; check_helper' helper.json >/dev/null
jq -L ../.. -e 'include "datasets"; check_datasets' datasets.json >/dev/null
jq -L ../.. -e 'include "lifecycle"; check_lifecycle' lifecycle.json >/dev/null
