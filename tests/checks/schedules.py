"""Native schedules of every kind, as an account without rights reads them."""

import json

from . import Probes, equal, expect


def units(text):
    blocks = (
        dict(line.split("=", 1) for line in block.splitlines())
        for block in text.split("\n\n")
        if block.strip()
    )
    return {block["Id"]: block for block in blocks}


def check_report(report):
    probes = Probes(report["probes"])
    with expect("every probe succeeds without rights"):
        probes.succeed(*probes.by_name)

    found = units(probes.out("units"))
    times = {timer["unit"]: timer for timer in json.loads(probes.out("times"))}
    with expect("a timer with a drop-in and a time as a number"):
        timer = found["zfs-scrub-monthly@tank.timer"]
        equal(timer["Unit"], "zfs-scrub@tank.service")
        equal(timer["UnitFileState"], "enabled")
        assert "*-*-15 04:00:00" in timer["TimersCalendar"], timer
        next_run = times["zfs-scrub-monthly@tank.timer"]["next"]
        assert next_run > report["at"] * 1_000_000, next_run

    with expect("the operator's timer, and none that is off"):
        equal(found["nightly.timer"]["Unit"], "zfs-trim@tank.service")
        off = found.get("zfs-trim-weekly@tank.timer", {"ActiveState": "inactive"})
        equal(off["ActiveState"], "inactive")

    with expect("a run that failed and one that did not"):
        equal(found["zfs-scrub@gone.service"]["Result"], "exit-code")
        done = found["zfs-scrub@tank.service"]
        equal(done["Result"], "success")
        assert done["ExecMainStartTimestamp"].startswith("@"), done

    with expect("properties of Debian's cron job and zfs-auto-snapshot"):
        datasets = json.loads(probes.out("properties"))["datasets"]
        values = {
            name: {key: p["value"] for key, p in dataset["properties"].items()}
            for name, dataset in datasets.items()
        }
        equal(values["tank"]["org.debian:periodic-trim"], "enable")
        equal(values["big b"]["org.debian:periodic-scrub"], "disable")
        equal(values["tank/media"]["com.sun:auto-snapshot"], "false")

    with expect("every file is readable"):
        files = {file["path"] for file in report["files"]}
        assert {
            "/etc/cron.d/zfsutils-linux",
            "/etc/cron.daily/zfs-auto-snapshot",
            "/etc/sanoid/sanoid.conf",
            "/usr/share/sanoid/sanoid.defaults.conf",
            "/etc/smartd.conf",
        } <= files, files
