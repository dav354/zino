"""Inventory queries as an unprivileged reader, on the live report and the saved fixtures."""

import re

from . import CheckFailed, decode, equal, expect

DENIED = "Permission denied"


def check_inventory(probes, listing, status, features, datasets, properties):
    documents = [listing, status, features, datasets, properties]

    def stdout(probe):
        return decode(probe["stdout"], "invalid inventory JSON")

    with expect("unexpected reader, versions or device permissions"):
        identity, versions, device = probes["baseline"]
        assert all(p["exit"] == 0 and p["stderr"] == "" for p in probes["baseline"])
        assert identity["stdout"].startswith("uid=65534(nobody) ")
        assert re.fullmatch(r"zfs-[^\n]+\nzfs-kmod-[^\n]+\n", versions["stdout"])
        equal(device["stdout"], "666 root root\n")

    with expect("unexpected empty host response"):
        empty = probes["empty"]
        equal([p["exit"] for p in empty], [0] * 5)
        equal([p["stderr"] for p in empty], ["", "", "", "no datasets available\n", ""])
        equal(empty[0]["stdout"], "")
        assert all(stdout(p)["pools"] == {} for p in empty[1:3])
        assert all(stdout(p)["datasets"] == {} for p in empty[3:])

    with expect("expected device permission errors"):
        equal(
            [p["argv"] for p in probes["denied"]], [p["argv"] for p in probes["empty"]]
        )
        for probe in probes["denied"]:
            assert probe["exit"] == 1 and probe["stdout"] == "", probe
            assert probe["stderr"].startswith(DENIED), probe

    with expect("unexpected commands or JSON versions"):
        versions = [d["output_version"] for d in documents]
        equal(
            [v["command"] for v in versions],
            ["zpool list", "zpool status", "zpool get", "zfs list", "zfs get"],
        )
        assert all((v["vers_major"], v["vers_minor"]) == (0, 1) for v in versions)

    pools = listing.get("pools")
    status = status.get("pools")
    features = features.get("pools")
    datasets = datasets.get("datasets")
    properties = properties.get("datasets")

    with expect("inconsistent pool identity or health"):
        for pool in ("archive", "tank"):
            guid = pools[pool]["pool_guid"]
            assert re.fullmatch(r"[0-9]+", guid)
            equal(
                [status[pool]["pool_guid"], features[pool]["pool_guid"]], [guid, guid]
            )
            equal(pools[pool]["properties"]["health"]["value"], status[pool]["state"])
            equal(features[pool]["properties"]["readonly"]["value"], "off")
        assert pools["archive"]["pool_guid"] != pools["tank"]["pool_guid"]

    with expect("expected a degraded mirror with one faulted member"):
        equal(
            [status["archive"]["state"], status["tank"]["state"]],
            ["DEGRADED", "ONLINE"],
        )
        mirror = status["archive"]["vdevs"]["archive"]["vdevs"]["mirror-0"]
        equal([mirror["vdev_type"], mirror["state"]], ["mirror", "DEGRADED"])
        members = {name: member["state"] for name, member in mirror["vdevs"].items()}
        equal([members["vdc"], members["vdd"]], ["ONLINE", "FAULTED"])

    with expect("unexpected pool features"):
        archive = features["archive"]["properties"]
        tank = features["tank"]["properties"]
        equal(archive["compatibility"]["value"], "legacy")
        equal(archive["feature@lz4_compress"]["value"], "disabled")
        equal(tank["feature@lz4_compress"]["value"], "active")
        equal(tank["feature@large_blocks"]["value"], "enabled")

    with expect("inconsistent dataset identity"):
        equal(sorted(datasets), sorted(properties))
        for name, dataset in datasets.items():
            guid = dataset["properties"]["guid"]["value"]
            assert re.fullmatch(r"[0-9]+", guid)
            equal([dataset["name"], properties[name]["name"]], [name, name])
            equal(properties[name]["properties"]["guid"]["value"], guid)

    with expect("unexpected mount state or property source"):
        equal(datasets["tank/media"]["properties"]["mounted"]["value"], "yes")
        equal(datasets["tank/media/photos"]["properties"]["mounted"]["value"], "no")
        media = properties["tank/media"]["properties"]
        equal(media["compression"]["value"], "lz4")
        equal(media["compression"]["source"], {"type": "INHERITED", "data": "tank"})
        equal(media["quota"]["value"], "134217728")
        equal(media["quota"]["source"]["type"], "LOCAL")

    with expect("expected a 32 MiB zvol and a locked filesystem"):
        equal(datasets["tank/volume"]["type"], "VOLUME")
        equal(datasets["tank/volume"]["properties"]["volsize"]["value"], "33554432")
        equal(datasets["tank/locked"]["properties"]["mounted"]["value"], "no")
        equal(
            properties["tank/locked"]["properties"]["keystatus"]["value"], "unavailable"
        )


def check_report(report):
    """The live report carries the documents as captured output."""
    with expect("unexpected inventory probes"):
        probes = report["healthy"] + report["inventory"]
        assert all(p["exit"] == 0 and p["stderr"] == "" for p in probes)
        equal(
            [p["argv"] for p in report["inventory"]],
            [p["argv"] for p in report["empty"]],
        )
    documents = [
        decode(p["stdout"], "invalid inventory JSON") for p in report["inventory"]
    ]
    if len(documents) != 5:
        raise CheckFailed("unexpected inventory probes", f"{len(documents)} documents")
    check_inventory(report, *documents)
