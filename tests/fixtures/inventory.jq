# Use the same checks on the live report and the saved fixtures.
def check(message; condition): if condition then . else error(message) end;

def decode: try fromjson catch error("invalid inventory JSON");

def check_inventory:
.[0] as $probes |
.[1].pools as $pools |
.[2].pools as $status |
.[3].pools as $features |
.[4].datasets as $datasets |
.[5].datasets as $properties |

check("unexpected reader, versions or device permissions"; $probes |
    (.baseline | length == 3 and all(.[]; .exit == 0 and .stderr == "")) and
    (.baseline[0].stdout | startswith("uid=65534(nobody) ")) and
    (.baseline[1].stdout | test("^zfs-[^\n]+\nzfs-kmod-[^\n]+\n$")) and
    .baseline[2].stdout == "666 root root\n"
) |
check("unexpected empty host response"; $probes |
    (.empty | length == 5 and all(.[]; .exit == 0)) and
    (.empty | map(.stderr)) == ["", "", "", "no datasets available\n", ""] and
    .empty[0].stdout == "" and
    all(.empty[1:3][]; (.stdout | decode).pools == {}) and
    all(.empty[3:][]; (.stdout | decode).datasets == {})
) |
check("expected device permission errors"; $probes |
    (.empty | map(.argv)) == (.denied | map(.argv)) and
    all(.denied[]; .exit == 1 and .stdout == "" and (.stderr | startswith("Permission denied")))
) |
check("unexpected commands or JSON versions";
    (.[1:] | map(.output_version.command)) == ["zpool list", "zpool status", "zpool get", "zfs list", "zfs get"] and
    all(.[1:][]; .output_version.vers_major == 0 and .output_version.vers_minor == 1)
) |
check("inconsistent pool identity or health"; all("archive", "tank"; . as $pool |
    ($pools[$pool].pool_guid | test("^[0-9]+$")) and
    $pools[$pool].pool_guid == $status[$pool].pool_guid and
    $pools[$pool].pool_guid == $features[$pool].pool_guid and
    $pools[$pool].properties.health.value == $status[$pool].state and
    $features[$pool].properties.readonly.value == "off"
) and $pools.archive.pool_guid != $pools.tank.pool_guid) |
check("expected a degraded mirror with one faulted member";
    $status.archive.state == "DEGRADED" and $status.tank.state == "ONLINE" and
    ($status.archive.vdevs.archive.vdevs["mirror-0"] |
        .vdev_type == "mirror" and .state == "DEGRADED" and
        .vdevs.vdc.state == "ONLINE" and .vdevs.vdd.state == "FAULTED")
) |
check("unexpected pool features";
    $features.archive.properties.compatibility.value == "legacy" and
    $features.archive.properties["feature@lz4_compress"].value == "disabled" and
    $features.tank.properties["feature@lz4_compress"].value == "active" and
    $features.tank.properties["feature@large_blocks"].value == "enabled"
) |
check("inconsistent dataset identity"; ($datasets | keys) == ($properties | keys) and
    all($datasets | keys[]; . as $name |
        $datasets[$name].name == $name and $properties[$name].name == $name and
        ($datasets[$name].properties.guid.value | test("^[0-9]+$")) and
        $datasets[$name].properties.guid.value == $properties[$name].properties.guid.value)
) |
check("unexpected mount state or property source";
    $datasets["tank/media"].properties.mounted.value == "yes" and
    $datasets["tank/media/photos"].properties.mounted.value == "no" and
    ($properties["tank/media"].properties |
        .compression.value == "lz4" and .compression.source == {type: "INHERITED", data: "tank"} and
        .quota.value == "134217728" and .quota.source.type == "LOCAL")
) |
check("expected a 32 MiB zvol and a locked filesystem";
    $datasets["tank/volume"].type == "VOLUME" and
    $datasets["tank/volume"].properties.volsize.value == "33554432" and
    $datasets["tank/locked"].properties.mounted.value == "no" and
    $properties["tank/locked"].properties.keystatus.value == "unavailable"
) | true;
