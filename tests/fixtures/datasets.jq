# Native dataset operations in the disposable Debian guest, not the zfsui helper.
def check(message; condition): if condition then . else error(message) end;

def check_datasets:
    INDEX(.probes[]; .name) as $p |
    def succeeds(names): all(names[]; $p[.].exit == 0);
    def refuses(names): all(names[]; $p[.] |
        .exit == (if .argv[1] == "set" then 255 else 1 end) and (.stderr | length > 0));
    def datasets(name): $p[name].stdout | fromjson | .datasets;
    def prop(name; dataset; key): datasets(name)[dataset].properties[key];
    def snapshot_names(name): datasets(name) | keys;
    check("unique probes, no timeout"; (.probes | length) == ($p | length) and
        all(.probes[]; .exit == 0 or .exit == 1 or .exit == 255)) |
    check("sudo accepts only the literal argument list";
        $p["sudo-exact"].stdout == "helper --datasets tank/media\n" and succeeds(["sudo-exact"]) and
        refuses(["sudo-parent", "sudo-sibling", "sudo-child", "sudo-extra", "sudo-plain"])) |
    check("the operator reads the same properties as root";
        succeeds(["properties-alice", "properties-root", "features", "max-record-alice", "max-record-root"]) and
        datasets("properties-alice") == datasets("properties-root") and
        $p["max-record-alice"].stdout == $p["max-record-root"].stdout and
        ($p["max-record-alice"].stdout | rtrimstr("\n") | tonumber) >= 1048576) |
    check("no delegated writes"; refuses(["snapshot-alice", "set-alice", "inherit-alice"]) and
        all($p["snapshot-alice", "set-alice", "inherit-alice"]; .stderr | contains("permission denied"))) |
    check("feature restrictions on the legacy pool";
        ($p.features.stdout | fromjson | .pools) as $pools |
        all(["feature@zstd_compress", "feature@large_blocks"][]; . as $feature |
            $pools.other.properties[$feature].value == "disabled" and
            $pools.tank.properties[$feature].value == "enabled") and
        refuses(["legacy-compression", "legacy-recordsize"])) |
    check("empty is not a denied or missing dataset";
        succeeds(["empty-alice", "empty-root"]) and snapshot_names("empty-alice") == [] and
        snapshot_names("empty-root") == [] and $p["empty-alice"].stderr == "no datasets available\n" and
        refuses(["missing", "denied"])) |
    check("a collision is atomic"; succeeds(["single", "after-collision"]) and refuses(["collision"]) and
        snapshot_names("after-collision") == ["tank/media/photos@taken"]) |
    check("explicit snapshot list and zvol";
        succeeds(["tree", "volume", "tree-alice", "tree-root", "depth-one", "volume-list"]) and
        datasets("tree-alice") == datasets("tree-root") and
        snapshot_names("tree-alice") == ["tank/media/local/child@daily", "tank/media/local@daily",
            "tank/media/photos@daily", "tank/media/photos@taken", "tank/media/volume@alone",
            "tank/media/volume@daily", "tank/media@daily"] and
        snapshot_names("depth-one") == ["tank/media@daily"] and
        snapshot_names("volume-list") == ["tank/media/volume@alone", "tank/media/volume@daily"] and
        all(datasets("tree-alice")[]; .type == "SNAPSHOT" and .name == (.dataset + "@" + .snapshot_name) and
            (.createtxg | test("^[0-9]+$")) and
            (.properties.guid.value | test("^[0-9]+$")) and (.properties.creation.value | tonumber) > 0) and
        ([datasets("tree-alice")[] | select(.name | endswith("@daily")) | .createtxg] | unique | length) == 1) |
    check("a locked snapshot does not load a key";
        succeeds(["locked-status", "locked", "locked-after"]) and
        prop("locked-status"; "tank/locked"; "keystatus").value == "unavailable" and
        datasets("locked-status") == datasets("locked-after")) |
    check("set and inherit only where applicable";
        succeeds(["set-compression", "set-atime", "set-recordsize", "set-quota", "set-reservation",
            "volume-compression", "volume-reservation", "overrides", "mount-options", "inherit-compression",
            "inherit-atime", "inherit-recordsize", "clear-quota", "clear-reservation", "volume-clear",
            "volume-inherit", "restored"]) and
        refuses(["volume-atime", "volume-recordsize", "volume-quota", "invalid-recordsize",
            "impossible-reservation", "inherit-quota", "inherit-reservation"])) |
    check("local values and inherited descendants";
        datasets("overrides") as $d | $d["tank/media"].properties as $m |
        [$m.compression.value, $m.atime.value, $m.recordsize.value, $m.quota.value, $m.reservation.value] ==
            ["zstd", "off", "1048576", "134217728", "16777216"] and
        all($m | del(.guid)[]; .source.type == "LOCAL") and
        ($p["mount-options"].stdout | split(",") | index("noatime") != null) and
        $d["tank/media/photos"].properties.compression.source == {type: "INHERITED", data: "tank/media"} and
        $d["tank/media/local/child"].properties.compression.value == "off" and
        $d["tank/media-old"].properties.compression.value == "lz4" and
        $d["tank/media/volume"].properties.reservation.value == "8388608") |
    check("inherit restores the source; clearing a limit leaves a local zero";
        (datasets("properties-root") |
            .["tank/media"].properties.quota.source.type = "LOCAL" |
            .["tank/media", "tank/media/volume"].properties.reservation.source.type = "LOCAL") == datasets("restored") and
        all(datasets("restored")["tank/media"].properties | .quota, .reservation; .value == "0")) |
    check("a name can be reused with a different GUID";
        succeeds(["rename", "replace", "identities"]) and
        prop("properties-root"; "tank/media/photos"; "guid").value == prop("identities"; "tank/media/renamed"; "guid").value and
        prop("identities"; "tank/media/photos"; "guid").value != prop("identities"; "tank/media/renamed"; "guid").value);
