"""Native dataset lifecycle operations in the disposable Debian guest, not the zfsui helper."""

from . import Probes, decode, equal, expect

DOCS = "tank/media/docs"


def check_report(report):
    with expect("unique probes, no timeout"):
        assert report["probes"]
        p = Probes(report["probes"])
        assert all(probe["exit"] in (0, 1, 2, 255) for probe in report["probes"])

    def same(*names):
        """The operator and root get the same successful answer."""
        for name in names:
            p.succeed(f"{name}-alice", f"{name}-root")
            equal(p.out(f"{name}-alice"), p.out(f"{name}-root"))

    with expect("dependencies and dry runs need no privileges"):
        same("deps", "dry-leaf", "dry-snap", "holds", "clones")
        # The guest can visit sibling datasets in either order.
        *destroyed, reclaim = p.out("dry-snap-root").splitlines()
        equal(reclaim, "reclaim\t0")
        names = ("tank/media", DOCS, "tank/media/a", "tank/media/a/b", "tank/media/old")
        equal(sorted(destroyed), sorted(f"destroy\t{name}@old" for name in names))
        p.refuse("holds-json-alice", "holds-json-root", code=2)
        equal(p.prop("clones-root", "tank/media/check", "origin")["value"], f"{DOCS}@b")
        equal(p.prop("clones-root", f"{DOCS}@b", "clones")["value"], "tank/media/check")

    with expect("comparison and snapshot files need root"):
        p.refuse("diff-alice", "diff-live-alice", "private-alice")
        p.succeed("diff-root", "diff-live-root", "private-root")
        lines = p.out("diff-root").splitlines()
        assert "R\t/mnt/media/docs/private.txt\t/mnt/media/docs/renamed.txt" in lines
        assert "+\t/mnt/media/docs/with\\0040space.txt" in lines
        assert "+\t/mnt/media/docs/with\\0012newline.txt" in lines
        equal(p.out("diff-size").split()[0], "3008")

    with expect("dry runs do not see holds; destroys and rollbacks refuse dependents"):
        p.succeed("clone", "hold", "dry-held", "release")
        p.succeed("destroy-leaf", "destroy-snaps", "destroy-clone")
        p.refuse("destroy-origin", "destroy-held", "destroy-parent")
        p.refuse("rollback-older", "rollback-clone")
        assert "dependent clones" in p.err("destroy-origin")
        assert "being held" in p.err("destroy-held")
        assert "clones of previous snapshots" in p.err("rollback-clone")

    with expect("a busy filesystem still rolls back"):
        p.succeed("rollback-busy", "rollback-done")
        equal(p.out("rollback-done"), f"first version\n{DOCS}@a\n")

    with expect(
        "destroy dry runs omit bookmarks and rollback -r removes only newer bookmarks"
    ):
        same("bookmarks", "marked-deps", "dry-marked")
        p.succeed(
            "bookmarks-empty", "rollback-past-mark", "bookmarks-after", "destroy-marked"
        )
        equal(p.datasets("bookmarks-empty"), {})
        equal(p.out("dry-marked-root"), f"destroy\t{DOCS}@a\ndestroy\t{DOCS}\n")
        p.refuse("rollback-marked")
        assert f"{DOCS}#send" in p.err("rollback-marked")
        marks = p.datasets("bookmarks-alice")
        created = int(p.datasets("marked-deps-alice")[f"{DOCS}@a"]["createtxg"])
        equal(sorted(marks), [f"{DOCS}#base", f"{DOCS}#send"])
        equal(int(marks[f"{DOCS}#base"]["createtxg"]), created)
        assert int(marks[f"{DOCS}#send"]["createtxg"]) > created
        del marks[f"{DOCS}#send"]
        equal(p.datasets("bookmarks-after"), marks)

    with expect(
        "destroying the last clone removes its deferred origin unlisted by the dry run"
    ):
        same("deferred", "snap-state", "clone-origin", "dry-clone", "dry-one")
        equal(p.out("dry-one-alice"), "destroy\ttank/media/old@two\nreclaim\t0\n")
        equal(p.out("dry-clone-alice"), "destroy\ttank/media/last-clone\n")
        name = "tank/media/deferred@send"
        origin = p.datasets("deferred-alice")[name]
        equal(origin, p.datasets("snap-state-alice")[name])
        values = {key: prop["value"] for key, prop in origin["properties"].items()}
        equal([values["defer_destroy"], values["userrefs"]], ["on", "0"])
        equal(values["clones"], "tank/media/last-clone")
        equal(
            p.prop("clone-origin-alice", "tank/media/last-clone", "origin")["value"],
            name,
        )
        p.succeed("destroy-last-clone", "deferred-after")
        equal(p.datasets("deferred-after"), {})

    with expect("creation and recursive inheritance"):
        p.succeed(
            "create-fs", "create-vol", "create-props", "inherit-r", "inherit-after"
        )
        p.refuse("create-taken", "create-below-volume")
        films = p.datasets("create-props")["tank/media/films"]["properties"]
        for key, value in (("recordsize", "1048576"), ("atime", "off")):
            equal([films[key]["value"], films[key]["source"]["type"]], [value, "LOCAL"])
        for name, dataset in p.datasets("inherit-after").items():
            assert dataset["properties"]["compression"]["source"]["type"] != "LOCAL", (
                name
            )

    with expect("passphrases on standard input stay out of history and the journal"):
        assert report["passphrase_leaked"] is False
        p.succeed(
            "enc-short", "enc-create", "enc-state", "unmount", "unload", "load-right"
        )
        p.succeed("mount", "change-key", "enc-file", "keyed-unload", "keyed-load")
        p.refuse("enc-tooshort")
        p.refuse("unload-mounted", "load-wrong", code=255)
        private = p.datasets("enc-state")["tank/media/private"]["properties"]
        for key, value in (
            ("encryptionroot", "tank/media/private"),
            ("keystatus", "available"),
            ("keyformat", "passphrase"),
            ("keylocation", "prompt"),
        ):
            equal((key, private[key]["value"]), (key, value))

    found = decode(p.out("openat2"))
    with expect(
        "restore verifies mount identities and can publish without overwriting"
    ):
        mount = "/mnt/media/docs"
        equal(found["dataset_mount"], {"at": mount, "type": "zfs", "source": DOCS})
        equal(
            found["snapshot_mount"],
            {"at": f"{mount}/.zfs/snapshot/b", "type": "zfs", "source": f"{DOCS}@b"},
        )
        equal([found["tmpfile"], found["publish_new"]], [None, None])
        equal(found["publish_existing"], "EEXIST")
        equal(found["published_contents"], "probe only\n")
        p.succeed("restore-timing")
        timing = decode(p.out("restore-timing"))
        equal(timing["bytes"], 67108864)
        assert timing["copy_ms"] >= 0 and timing["verify_ms"] >= 0

    with expect("openat2 enters the snapshot mount once, then stays beneath it"):
        p.succeed("openat2")
        assert found["snapshot_dev_differs"]
        for key, value in (
            ("direct_no_xdev", "EXDEV"),
            ("direct_xdev_allowed", None),
            ("snapshot_dir", None),
            ("inside_snapshot", None),
            ("content", "second version\n"),
            ("symlink", "ELOOP"),
            ("dotdot", "EXDEV"),
            ("submount", "EXDEV"),
            ("exists", "EEXIST"),
            ("create", None),
            ("sparse", {"size": 67108864, "blocks": 1}),
        ):
            equal((key, found[key]), (key, value))
