"""Native scrub, TRIM and resilver states as an unprivileged reader sees them."""

import re

from . import by_name, check_versions, decode, equal, expect

STAGES = [
    "idle",
    "scrub-running",
    "scrub-paused",
    "scrub-cancelled",
    "timer-scrub-running",
    "timer-scrub-stopped",
    "timer-scrub-finished",
    "trim-running",
    "trim-suspended",
    "trim-finished",
    "resilver-running",
    "resilver-finished",
]


class Stage:
    def __init__(self, stage):
        self.probes = stage["probes"]

    @property
    def pool(self):
        return decode(self.probes[0]["stdout"], "invalid status JSON")["pools"]["tank"]

    @property
    def scan(self):
        return self.pool.get("scan_stats")

    @property
    def paused(self):
        return self.scan["scrub_pause"] != "0"

    @property
    def unit(self):
        lines = self.probes[1]["stdout"].splitlines()
        return dict(line.split("=", 1) for line in lines if "=" in line)

    def leaves(self):
        def walk(value):
            if isinstance(value, dict):
                if value.get("vdev_type") == "disk":
                    yield value
                for child in value.values():
                    yield from walk(child)
            elif isinstance(value, list):
                for child in value:
                    yield from walk(child)

        return list(walk(self.pool))

    def trim_states(self):
        return [leaf["trim_state"] for leaf in self.leaves() if leaf["name"] != "vdd"]


def journal(probe):
    return [decode(line) for line in probe["stdout"].splitlines() if line]


def zed_classes(probe):
    pattern = re.compile(r"eid=[0-9]+ class=([a-z_]+) pool='tank'")
    matches = (pattern.match(entry["MESSAGE"]) for entry in journal(probe))
    return [match[1] for match in matches if match]


def check_report(report):
    baseline = report["baseline"]
    schedules = report["schedules"]

    with expect("unexpected reader, versions or permissions"):
        assert report["timers_present"]
        assert all(p["exit"] == 0 and p["stderr"] == "" for p in baseline)
        out = [p["stdout"] for p in baseline]
        assert re.fullmatch(
            r"uid=[0-9]+\(watcher\) gid=([0-9]+)\(watcher\) groups=\1\(watcher\)\n",
            out[0],
        )
        check_versions(out[1])
        equal(out[2], "666 root root\n")
        equal(out[3], "1048576\n")
        equal(out[5], "active\nactive\n")
        equal(
            out[6],
            "/var/log/journal 2755 root systemd-journal\n"
            "/run/log/journal 2755 root systemd-journal\n",
        )

    with expect("expected Debian's timer templates and cron job"):
        assert all(p["exit"] == 0 for p in schedules)
        for unit in (
            "zfs-scrub-monthly@.timer",
            "zfs-scrub@.service",
            "zfs-trim-weekly@.timer",
            "zfs-trim@.service",
        ):
            assert unit in schedules[0]["stdout"], unit
        # Ubuntu names both programs without their paths.
        assert re.search(
            r"ExecStop=-(/bin/)?sh -c '(/usr/sbin/)?zpool scrub -p %i",
            schedules[1]["stdout"],
        )
        assert "/usr/lib/zfs-linux/scrub" in schedules[3]["stdout"]
        assert "/usr/lib/zfs-linux/trim" in schedules[3]["stdout"]
        assert "Unit=zfs-scrub@tank.service" in schedules[6]["stdout"]
        assert "Unit=zfs-trim@tank.service" in schedules[6]["stdout"]

    with expect("unexpected stages"):
        equal([stage["stage"] for stage in report["stages"]], STAGES)
        for stage in report["stages"]:
            assert all(p["exit"] == 0 and p["stderr"] == "" for p in stage["probes"]), (
                stage
            )
        s = {
            name: Stage(stage)
            for name, stage in by_name(report["stages"], "stage").items()
        }

    with expect("unexpected scrub states over SSH"):
        running, stopped = s["scrub-running"], s["scrub-cancelled"]
        assert s["idle"].scan is None
        equal([running.scan["function"], running.scan["state"]], ["SCRUB", "SCANNING"])
        assert not running.paused
        assert (
            s["scrub-paused"].scan["state"] == "SCANNING" and s["scrub-paused"].paused
        )
        assert stopped.scan["state"] == "CANCELED" and stopped.scan["end_time"] != "0"
        equal(running.scan["start_time"], stopped.scan["start_time"])

    # Stopping the unit pauses the scrub; the next invocation resumes the same scrub.
    with expect("unexpected scrub states under the timer unit"):
        running, stopped, finished = (
            s[f"timer-scrub-{state}"] for state in ("running", "stopped", "finished")
        )
        equal([running.scan["state"], running.paused], ["SCANNING", False])
        equal(running.unit["ActiveState"], "active")
        equal([stopped.scan["state"], stopped.paused], ["SCANNING", True])
        equal(stopped.unit["ActiveState"], "inactive")
        equal(finished.scan["state"], "FINISHED")
        equal(
            [finished.unit["ActiveState"], finished.unit["Result"]],
            ["inactive", "success"],
        )
        equal(
            len({stage.scan["start_time"] for stage in (running, stopped, finished)}), 1
        )
        assert running.scan["start_time"] != s["scrub-running"].scan["start_time"]
        assert running.unit["InvocationID"] != finished.unit["InvocationID"]

    with expect("unexpected TRIM states"):
        equal(s["idle"].trim_states(), ["UNTRIMMED"] * 2)
        equal(s["trim-running"].trim_states(), ["ACTIVE"] * 2)
        equal(s["trim-suspended"].trim_states(), ["SUSPENDED"] * 2)
        equal(s["trim-finished"].trim_states(), ["COMPLETE"] * 2)
        equal(s["trim-finished"].unit["Result"], "success")

    with expect("unexpected resilver states"):
        for name, state in (
            ("resilver-running", "SCANNING"),
            ("resilver-finished", "FINISHED"),
        ):
            equal(
                [s[name].scan["function"], s[name].scan["state"]], ["RESILVER", state]
            )
        leaves = sorted(leaf["name"] for leaf in s["resilver-finished"].leaves())
        equal(leaves, ["vdb", "vdd"])

    with expect("expected denied history and events, and no JSON events"):
        (history,), (events, json_events) = report["history"], report["events"]
        assert history["exit"] == 1 and "permission denied" in history["stderr"]
        assert events["exit"] == 255
        assert "cannot get event: permission denied" in events["stderr"]
        assert json_events["exit"] == 2
        assert json_events["stderr"].startswith("invalid option 'j'")
        reference = report["root_reference"][0]
        assert reference["exit"] == 0
        assert "sysevent.fs.zfs.scrub_start" in reference["stdout"]

    with expect("expected journal access only with systemd-journal"):
        equal(
            [p["as"] for p in report["journal"]],
            ["watcher", "watcher", "journal", "journal"],
        )
        for probe in report["journal"][:2]:
            assert probe["exit"] == 1 and probe["stdout"] == ""
            assert "insufficient permissions" in probe["stderr"]
        assert all(p["exit"] == 0 for p in report["journal"][2:])

    with expect("expected ZED events in the journal"):
        zed = zed_classes(report["journal"][2])
        equal(
            [name for name in zed if name.startswith("scrub_")],
            [
                "scrub_start",
                "scrub_paused",
                "scrub_abort",
                "scrub_start",
                "scrub_paused",
                "scrub_resume",
                "scrub_finish",
            ],
        )
        equal(
            [name for name in zed if name.startswith("resilver_")],
            ["resilver_start", "resilver_finish"],
        )
        for name in ("trim_start", "trim_suspend", "trim_resume", "trim_finish"):
            equal((name, zed.count(name)), (name, 2))

    with expect(
        "expected two scrub invocations and one TRIM invocation in the journal"
    ):
        units = journal(report["journal"][3])
        for unit, count in (
            ("zfs-scrub@tank.service", 2),
            ("zfs-trim@tank.service", 1),
        ):
            runs = {
                entry.get("INVOCATION_ID")
                for entry in units
                if entry.get("UNIT") == unit
            }
            equal((unit, len(runs)), (unit, count))
        assert all(
            re.match(r"s=[0-9a-f]+;i=[0-9a-f]+;", entry["__CURSOR"]) for entry in units
        )
