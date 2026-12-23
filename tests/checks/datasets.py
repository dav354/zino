"""Native dataset operations in the disposable Debian guest, not the zfsui helper."""

import copy
import re

from . import Probes, decode, equal, expect


def check_report(report):
    with expect("unique probes, no timeout"):
        assert report["probes"]
        p = Probes(report["probes"])
        assert all(probe["exit"] in (0, 1, 255) for probe in report["probes"])

    def refuses(*names):
        for name in names:
            p.refuse(name, code=255 if p[name]["argv"][1] == "set" else 1)

    def snapshots(name):
        return sorted(p.datasets(name))

    with expect("sudo accepts only the literal argument list"):
        equal(p.out("sudo-exact"), "helper --datasets tank/media\n")
        p.succeed("sudo-exact")
        refuses("sudo-parent", "sudo-sibling", "sudo-child", "sudo-extra", "sudo-plain")

    with expect("the operator reads the same properties as root"):
        p.succeed("properties-alice", "properties-root", "features")
        p.succeed("max-record-alice", "max-record-root")
        equal(p.datasets("properties-alice"), p.datasets("properties-root"))
        equal(p.out("max-record-alice"), p.out("max-record-root"))
        assert int(p.out("max-record-alice")) >= 1048576

    with expect("no delegated writes"):
        writes = ("snapshot-alice", "set-alice", "inherit-alice")
        refuses(*writes)
        assert all("permission denied" in p.err(name) for name in writes)

    with expect("feature restrictions on the legacy pool"):
        pools = decode(p.out("features"))["pools"]
        for feature in ("feature@zstd_compress", "feature@large_blocks"):
            equal(pools["other"]["properties"][feature]["value"], "disabled")
            equal(pools["tank"]["properties"][feature]["value"], "enabled")
        refuses("legacy-compression", "legacy-recordsize")

    with expect("empty is not a denied or missing dataset"):
        p.succeed("empty-alice", "empty-root")
        equal([snapshots("empty-alice"), snapshots("empty-root")], [[], []])
        equal(p.err("empty-alice"), "no datasets available\n")
        refuses("missing", "denied")

    with expect("a collision is atomic"):
        p.succeed("single", "after-collision")
        refuses("collision")
        equal(snapshots("after-collision"), ["tank/media/photos@taken"])

    with expect("explicit snapshot list and zvol"):
        p.succeed(
            "tree", "volume", "tree-alice", "tree-root", "depth-one", "volume-list"
        )
        tree = p.datasets("tree-alice")
        equal(tree, p.datasets("tree-root"))
        equal(
            sorted(tree),
            [
                "tank/media/local/child@daily",
                "tank/media/local@daily",
                "tank/media/photos@daily",
                "tank/media/photos@taken",
                "tank/media/volume@alone",
                "tank/media/volume@daily",
                "tank/media@daily",
            ],
        )
        equal(snapshots("depth-one"), ["tank/media@daily"])
        equal(
            snapshots("volume-list"),
            ["tank/media/volume@alone", "tank/media/volume@daily"],
        )
        for snapshot in tree.values():
            equal(snapshot["type"], "SNAPSHOT")
            equal(
                snapshot["name"], f"{snapshot['dataset']}@{snapshot['snapshot_name']}"
            )
            assert re.fullmatch(r"[0-9]+", snapshot["createtxg"])
            assert re.fullmatch(r"[0-9]+", snapshot["properties"]["guid"]["value"])
            assert int(snapshot["properties"]["creation"]["value"]) > 0
        daily = {s["createtxg"] for name, s in tree.items() if name.endswith("@daily")}
        equal(len(daily), 1)

    with expect("a locked snapshot does not load a key"):
        p.succeed("locked-status", "locked", "locked-after")
        equal(
            p.prop("locked-status", "tank/locked", "keystatus")["value"], "unavailable"
        )
        equal(p.datasets("locked-status"), p.datasets("locked-after"))

    with expect("set and inherit only where applicable"):
        p.succeed(
            "set-compression", "set-atime", "set-recordsize", "set-sync", "set-quota"
        )
        p.succeed(
            "set-reservation",
            "volume-compression",
            "volume-sync",
            "volume-reservation",
            "overrides",
        )
        p.succeed(
            "mount-options",
            "inherit-compression",
            "inherit-atime",
            "inherit-recordsize",
            "inherit-sync",
        )
        p.succeed(
            "clear-quota",
            "clear-reservation",
            "volume-clear",
            "volume-inherit",
            "volume-inherit-sync",
            "restored",
        )
        refuses(
            "volume-atime",
            "volume-recordsize",
            "volume-quota",
            "invalid-recordsize",
            "invalid-sync",
        )
        refuses("impossible-reservation", "inherit-quota", "inherit-reservation")

    with expect("local values and inherited descendants"):
        overrides = {
            name: d["properties"] for name, d in p.datasets("overrides").items()
        }
        media = {
            key: prop for key, prop in overrides["tank/media"].items() if key != "guid"
        }
        equal(
            {key: prop["value"] for key, prop in media.items()},
            {
                "compression": "zstd",
                "atime": "off",
                "recordsize": "1048576",
                "sync": "disabled",
                "quota": "134217728",
                "reservation": "16777216",
            },
        )
        equal({prop["source"]["type"] for prop in media.values()}, {"LOCAL"})
        assert "noatime" in p.out("mount-options").split(",")
        inherited = overrides["tank/media/photos"]["compression"]["source"]
        equal(inherited, {"type": "INHERITED", "data": "tank/media"})
        equal(overrides["tank/media/local/child"]["compression"]["value"], "off")
        equal(overrides["tank/media-old"]["compression"]["value"], "lz4")
        equal(overrides["tank/media/photos"]["sync"]["value"], "disabled")
        equal(overrides["tank/media/volume"]["sync"]["value"], "always")
        equal(overrides["tank/media/volume"]["reservation"]["value"], "8388608")

    with expect("inherit restores the source; clearing a limit leaves a local zero"):
        wanted = copy.deepcopy(p.datasets("properties-root"))
        restored = p.datasets("restored")
        for name, key in (
            ("tank/media", "quota"),
            ("tank/media", "reservation"),
            ("tank/media/volume", "reservation"),
        ):
            wanted[name]["properties"][key]["source"]["type"] = "LOCAL"
        equal(restored, wanted)
        for key in ("quota", "reservation"):
            equal(restored["tank/media"]["properties"][key]["value"], "0")

    with expect("a name can be reused with a different GUID"):
        p.succeed("rename", "replace", "identities")
        renamed = p.prop("identities", "tank/media/renamed", "guid")["value"]
        equal(p.prop("properties-root", "tank/media/photos", "guid")["value"], renamed)
        assert p.prop("identities", "tank/media/photos", "guid")["value"] != renamed
