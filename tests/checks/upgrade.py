"""Features of old pools, what `zpool upgrade` makes of them and where the host says since when they exist."""

import json

from . import Probes, equal, expect

PREFIX = "feature@"
# Ubuntu's `zpool` skips a pool with this name, says so and ends without an error.
SKIPPED = "'zpool upgrade' is disabled for 'bpool'"


def features(probes, name):
    """The state of each feature by pool."""
    pools = json.loads(probes.out(name))["pools"]
    return {
        pool: {
            key.removeprefix(PREFIX): value["value"]
            for key, value in found["properties"].items()
            if key.startswith(PREFIX)
        }
        for pool, found in pools.items()
    }


def with_state(states, *wanted):
    return {name for name, state in states.items() if state in wanted}


def check_report(report):
    probes = Probes(report["probes"])
    with expect("an account without rights reads everything but upgrades nothing"):
        probes.succeed("version", "mounts", "before", "after", "later")
        assert probes["denied"]["exit"] != 0

    with expect("the module describes each feature of a pool"):
        about = {
            feature["name"].strip(): feature["activate_on_enable"].strip()
            for feature in report["features"]
        }
        before, after = features(probes, "before"), features(probes, "after")
        assert set(before["old"]) <= about.keys(), set(before["old"]) - about.keys()

    with expect("compatibility files name the releases"):
        files = {
            file["path"].rsplit("/", 1)[1]: file["text"] for file in report["files"]
        }
        for name, new in (
            ("openzfs-2.2", "head_errlog"),
            ("openzfs-2.3", "fast_dedup"),
        ):
            assert new in files[name].split(), name
            assert new not in files["openzfs-2.1-linux"].split(), name

    with expect("an upgrade enables all that `compatibility` permits"):
        probes.succeed("upgrade-old", "upgrade-limited", "upgrade-early")
        manual = {"dynamic_gang_header"} & about.keys()
        equal(with_state(after["old"], "disabled"), manual)
        newer = with_state(after["limited"], "disabled")
        equal(newer, with_state(before["old"], "disabled"))
        # The state right after an upgrade of a pool that had no feature.
        assert not with_state(before["early"], "enabled", "active")
        equal(with_state(after["early"], "disabled"), manual)
        at_once = {name for name, value in about.items() if value == "1"}
        active = with_state(after["early"], "active")
        equal(at_once - active, set())
        equal(active - at_once, {"enabled_txg", "log_spacemap", "spacemap_histogram"})

    with expect("a skipped, a read-only and a misconfigured pool stay as they were"):
        skipped = SKIPPED in probes["upgrade-bpool"]["stderr"]
        probes.succeed("upgrade-bpool")
        equal(after["bpool"] == before["bpool"], skipped)
        for pool in ("frozen", "broken"):
            assert probes[f"upgrade-{pool}"]["exit"] != 0, pool
            equal(after[pool], before[pool])

    with expect("a second upgrade does nothing and still succeeds"):
        probes.succeed("again")
        assert "already has all" in probes.out("again")
        assert probes["missing"]["exit"] != 0
        assert probes.out("history").rstrip().endswith("zpool upgrade old")

    with expect("the pool with /boot is mounted there"):
        assert "bpool /boot zfs " in probes.out("mounts")
        properties = json.loads(probes.out("before"))["pools"]["rpool"]["properties"]
        equal(properties["bootfs"]["value"], "rpool/system")

    with expect("a suspended pool gets no feature"):
        gone = json.loads(probes.out("suspended"))["pools"]["gone"]["properties"]
        equal(gone["health"]["value"], "SUSPENDED")
        for refused in ("upgrade-gone", "set-gone"):
            assert probes[refused]["exit"] == 1, refused
            assert "currently suspended" in probes[refused]["stderr"], refused
        probes.succeed("clear")
        still, now = (
            features(probes, name)["gone"] for name in ("suspended", "cleared")
        )
        equal(with_state(now, "disabled"), with_state(still, "disabled"))
