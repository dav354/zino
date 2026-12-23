#!/usr/bin/env python3
"""Check the saved guest fixtures and that broken observations are rejected."""

import copy
import hashlib
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from checks import (
    CheckFailed,
    datasets,
    decode,
    e2e,
    equal,
    expect,
    helper,
    inventory,
    lifecycle,
    metrics,
    tasks,
)

GUEST = HERE / "debian-13" / "openzfs-2.3.9"
UBUNTU = HERE / "ubuntu-26.04" / "openzfs-2.4.1"
PROXMOX = HERE / "proxmox-9.3" / "openzfs-2.4.4"
VENDOR = HERE.parents[1] / "crates/web/static/vendor"


def load(name, guest=GUEST):
    return json.loads((guest / name).read_text())


def load_inventory(guest):
    return [
        load(name, guest)
        for name in (
            "probes.json",
            "inventory-list.json",
            "inventory-status.json",
            "inventory-features.json",
            "inventory-datasets.json",
            "inventory-properties.json",
        )
    ]


def check_first_capture():
    with expect("an empty listing is a successful zero-byte answer"):
        # Preserve the distinction between an absent fixture and an empty one.
        equal((GUEST / "empty-list.stdout").read_bytes(), b"")
        empty = load("empty-status.json")
        equal(
            [empty["output_version"]["command"], empty["pools"]], ["zpool status", {}]
        )

    with expect("list and status agree on the healthy pool"):
        listing, status = load("healthy-list.json"), load("healthy-status.json")
        equal(listing["output_version"]["command"], "zpool list")
        equal(status["output_version"]["command"], "zpool status")
        listed, tank = listing["pools"]["tank"], status["pools"]["tank"]
        equal([listed["name"], tank["name"]], ["tank", "tank"])
        assert re.fullmatch(r"[0-9]+", listed["pool_guid"])
        equal(tank["pool_guid"], listed["pool_guid"])
        equal(
            [listed["properties"]["health"]["value"], tank["state"]],
            ["ONLINE", "ONLINE"],
        )
        size, allocated, free = (
            int(listed["properties"][key]["value"])
            for key in ("size", "allocated", "free")
        )
        equal(size, allocated + free)


def check_rejections(documents):
    """Change one observation at a time and require the specific rejection."""
    unsupported = json.loads((HERE / "synthetic" / "unsupported-get.json").read_text())

    with expect("expected only zfs get to reject -j"):
        probes = documents[0]
        equal(unsupported["argv"], probes["empty"][4]["argv"])
        equal([unsupported["exit"], unsupported["stdout"]], [2, ""])
        equal(unsupported["stderr"], "invalid option -- 'j'\n")
        status = decode(probes["empty"][1]["stdout"])
        equal(status["output_version"]["command"], "zpool status")

    def without_get(d):
        d[0]["empty"][4] = unsupported

    def without_module(d):
        d[0]["baseline"][1]["stdout"] = '{"zfs_version": {"userland": "zfs-2.3.9"}}'

    def cut_short(d):
        d[0]["empty"][3]["stdout"] = d[0]["empty"][3]["stdout"][:10]

    def other_version(d):
        d[3]["output_version"]["vers_major"] = 99

    def wrong_type(d):
        d[3]["pools"]["tank"]["properties"]["feature@lz4_compress"]["value"] = []

    def missing_mount(d):
        del d[4]["datasets"]["tank/media/photos"]["properties"]["mounted"]

    def missing_source(d):
        del d[5]["datasets"]["tank/media"]["properties"]["compression"]["source"][
            "data"
        ]

    def other_guid(d):
        d[5]["datasets"]["tank/media"]["properties"]["guid"]["value"] = "0"

    for change, reason in (
        (without_get, "unexpected empty host response"),
        (without_module, "unexpected reader, versions or device permissions"),
        (cut_short, "invalid inventory JSON"),
        (other_version, "unexpected commands or JSON versions"),
        (wrong_type, "unexpected pool features"),
        (missing_mount, "unexpected mount state or property source"),
        (missing_source, "unexpected mount state or property source"),
        (other_guid, "inconsistent dataset identity"),
    ):
        broken = copy.deepcopy(documents)
        change(broken)
        try:
            inventory.check_inventory(*broken)
        except CheckFailed as error:
            if error.reason != reason:
                raise CheckFailed(
                    f"{change.__name__} should fail as {reason!r}", str(error)
                ) from error
        else:
            raise CheckFailed(f"{change.__name__} was accepted")


def check_vendored_assets():
    for line in (VENDOR / "SHA256SUMS").read_text().splitlines():
        digest, name = line.split()
        actual = hashlib.sha256((VENDOR / name).read_bytes()).hexdigest()
        equal((name, actual), (name, digest))


def main():
    check_vendored_assets()
    e2e.check_names()
    check_first_capture()
    documents = load_inventory(GUEST)
    inventory.check_inventory(*documents)
    check_rejections(documents)
    tasks.check_report(load("tasks.json"))
    metrics.check_report(load("metrics.json"))
    # Proxmox VE always imports its own pool, so it has no empty inventory to check.
    inventory.check_inventory(*load_inventory(UBUNTU))
    for guest in (GUEST, UBUNTU, PROXMOX):
        helper.check_report(load("helper.json", guest))
        datasets.check_report(load("datasets.json", guest))
        lifecycle.check_report(load("lifecycle.json", guest))


if __name__ == "__main__":
    try:
        main()
    except CheckFailed as error:
        sys.exit(f"Fixture check failed: {error}")
