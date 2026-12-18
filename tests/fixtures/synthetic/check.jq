include "inventory";

# Mutate one observation at a time and require the specific rejection.
def reject(reason; change):
    (change | try check_inventory catch .) as $result |
    check("expected \(reason), got \($result)"; $result == reason);

check("invalid guest fixtures"; check_inventory) |
check("expected only zfs get to reject -j";
    ($unsupported | length) == 1 and $unsupported[0].argv == .[0].empty[4].argv and
    ($unsupported[0] | .exit == 2 and .stdout == "" and .stderr == "invalid option -- 'j'\n") and
    (.[0].empty[1].stdout | decode).output_version.command == "zpool status"
) |
reject("unexpected empty host response"; .[0].empty[4] = $unsupported[0]) |
reject("unexpected reader, versions or device permissions"; .[0].baseline[1].stdout = "zfs-2.3.9\n") |
reject("invalid inventory JSON"; .[0].empty[3].stdout |= .[0:10]) |
reject("unexpected commands or JSON versions"; .[3].output_version.vers_major = 99) |
reject("unexpected pool features"; .[3].pools.tank.properties["feature@lz4_compress"].value = []) |
reject("unexpected mount state or property source"; del(.[4].datasets["tank/media/photos"].properties.mounted)) |
reject("unexpected mount state or property source"; del(.[5].datasets["tank/media"].properties.compression.source.data)) |
reject("inconsistent dataset identity"; .[5].datasets["tank/media"].properties.guid.value = "0") |
true
