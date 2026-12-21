# Native dataset lifecycle operations in the disposable Debian guest, not the zfsui helper.
def check(message; condition): if condition then . else error(message) end;

def check_lifecycle:
    INDEX(.probes[]; .name) as $p |
    def succeeds(names): all(names[]; $p[.].exit == 0);
    def refuses(names; code): all(names[]; $p[.] | .exit == code and (.stderr | length > 0));
    def same(name): $p[name + "-alice"].stdout == $p[name + "-root"].stdout and
        succeeds([name + "-alice", name + "-root"]);
    def datasets(name): $p[name].stdout | fromjson | .datasets;
    ($p.openat2.stdout | fromjson) as $open |
    check("unique probes, no timeout"; (.probes | length) == ($p | length) and
        all(.probes[]; .exit == 0 or .exit == 1 or .exit == 2 or .exit == 255)) |
    check("dependencies and dry runs need no privileges";
        same("deps") and same("dry-leaf") and same("dry-snap") and same("holds") and same("clones") and
        # The guest can visit sibling datasets in either order.
        ($p["dry-snap-root"].stdout | split("\n") | .[-2:] == ["reclaim\t0", ""] and
            (.[0:-2] | sort) == (["destroy\ttank/media@old", "destroy\ttank/media/docs@old",
                "destroy\ttank/media/a@old", "destroy\ttank/media/a/b@old", "destroy\ttank/media/old@old"] | sort)) and
        refuses(["holds-json-alice", "holds-json-root"]; 2) and
        (datasets("clones-root") | .["tank/media/check"].properties.origin.value == "tank/media/docs@b" and
            .["tank/media/docs@b"].properties.clones.value == "tank/media/check")) |
    check("comparison and snapshot files need root";
        refuses(["diff-alice", "diff-live-alice", "private-alice"]; 1) and
        succeeds(["diff-root", "diff-live-root", "private-root"]) and
        ($p["diff-root"].stdout | contains("R\t/mnt/media/docs/private.txt\t/mnt/media/docs/renamed.txt\n") and
            contains("+\t/mnt/media/docs/with\\0040space.txt\n") and
            contains("+\t/mnt/media/docs/with\\0012newline.txt\n")) and
        ($p["diff-size"].stdout | test("^ *3008 "))) |
    check("dry runs do not see holds; destroys and rollbacks refuse dependents";
        succeeds(["clone", "hold", "dry-held", "release", "destroy-leaf", "destroy-snaps", "destroy-clone"]) and
        refuses(["destroy-origin", "destroy-held", "destroy-parent", "rollback-older", "rollback-clone"]; 1) and
        ($p["destroy-origin"].stderr | contains("dependent clones")) and
        ($p["destroy-held"].stderr | contains("being held")) and
        ($p["rollback-clone"].stderr | contains("clones of previous snapshots"))) |
    check("a busy filesystem still rolls back";
        succeeds(["rollback-busy", "rollback-done"]) and
        $p["rollback-done"].stdout == "first version\ntank/media/docs@a\n") |
    check("destroy dry runs omit bookmarks and rollback -r removes only newer bookmarks";
        same("bookmarks") and same("marked-deps") and same("dry-marked") and
        succeeds(["bookmarks-empty", "rollback-past-mark", "bookmarks-after", "destroy-marked"]) and
        datasets("bookmarks-empty") == {} and
        $p["dry-marked-root"].stdout == "destroy\ttank/media/docs@a\ndestroy\ttank/media/docs\n" and
        refuses(["rollback-marked"]; 1) and ($p["rollback-marked"].stderr | contains("tank/media/docs#send")) and
        (datasets("bookmarks-alice") as $marks |
            (datasets("marked-deps-alice")["tank/media/docs@a"].createtxg | tonumber) as $txg |
            ($marks | keys) == ["tank/media/docs#base", "tank/media/docs#send"] and
            ($marks["tank/media/docs#base"].createtxg | tonumber) == $txg and
            ($marks["tank/media/docs#send"].createtxg | tonumber) > $txg and
            datasets("bookmarks-after") == ($marks | del(.["tank/media/docs#send"])))) |
    check("destroying the last clone removes its deferred origin without listing it in the dry run";
        same("deferred") and same("snap-state") and same("clone-origin") and same("dry-clone") and same("dry-one") and
        $p["dry-one-alice"].stdout == "destroy\ttank/media/old@two\nreclaim\t0\n" and
        $p["dry-clone-alice"].stdout == "destroy\ttank/media/last-clone\n" and
        (datasets("deferred-alice")["tank/media/deferred@send"] as $origin |
            $origin == datasets("snap-state-alice")["tank/media/deferred@send"] and
            $origin.properties.defer_destroy.value == "on" and $origin.properties.userrefs.value == "0" and
            $origin.properties.clones.value == "tank/media/last-clone" and
            datasets("clone-origin-alice")["tank/media/last-clone"].properties.origin.value == "tank/media/deferred@send") and
        succeeds(["destroy-last-clone", "deferred-after"]) and datasets("deferred-after") == {}) |
    check("creation and recursive inheritance";
        succeeds(["create-fs", "create-vol", "create-props", "inherit-r", "inherit-after"]) and
        refuses(["create-taken", "create-below-volume"]; 1) and
        (datasets("create-props")["tank/media/films"].properties |
            .recordsize.value == "1048576" and .recordsize.source.type == "LOCAL" and
            .atime.value == "off" and .atime.source.type == "LOCAL") and
        all(datasets("inherit-after")[].properties.compression.source.type; . != "LOCAL")) |
    check("passphrases on standard input stay out of history and the journal";
        .passphrase_leaked == false and
        succeeds(["enc-short", "enc-create", "enc-state", "unmount", "unload", "load-right", "mount",
            "change-key", "enc-file", "keyed-unload", "keyed-load"]) and
        refuses(["enc-tooshort"]; 1) and refuses(["unload-mounted", "load-wrong"]; 255) and
        (datasets("enc-state")["tank/media/private"].properties |
            .encryptionroot.value == "tank/media/private" and .keystatus.value == "available" and
            .keyformat.value == "passphrase" and .keylocation.value == "prompt")) |
    check("restore verifies mount identities and can publish without overwriting";
        $open.dataset_mount == {at: "/mnt/media/docs", type: "zfs", source: "tank/media/docs"} and
        $open.snapshot_mount == {at: "/mnt/media/docs/.zfs/snapshot/b", type: "zfs", source: "tank/media/docs@b"} and
        ($open | has("tmpfile") and .tmpfile == null and .publish_existing == "EEXIST" and
            .publish_new == null and .published_contents == "probe only\n") and
        succeeds(["restore-timing"]) and ($p["restore-timing"].stdout | fromjson |
            .bytes == 67108864 and .copy_ms >= 0 and .verify_ms >= 0)) |
    check("openat2 enters the snapshot mount once, then stays beneath it";
        succeeds(["openat2"]) and $open.direct_no_xdev == "EXDEV" and $open.direct_xdev_allowed == null and
        $open.snapshot_dir == null and $open.snapshot_dev_differs and $open.inside_snapshot == null and
        $open.content == "second version\n" and $open.symlink == "ELOOP" and $open.dotdot == "EXDEV" and
        $open.submount == "EXDEV" and $open.exists == "EEXIST" and $open.create == null and
        $open.sparse == {size: 67108864, blocks: 1});
