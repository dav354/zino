"""Linux metric sources an unprivileged reader saw in the Debian guest.

Each phase ran a known workload between two readings; the deltas must match it.
"""

import re

from . import by_name, equal, expect

PHASES = ["idle", "cpu", "raw-disk", "loopback", "pool"]


class Reading:
    def __init__(self, files):
        self.files = files

    def lines(self, name):
        return self.files[name]["stdout"].splitlines()

    def uptime(self):
        return float(self.lines("/proc/uptime")[0].split()[0])

    def ticks(self):
        # user nice system idle iowait irq softirq steal; guest time is already in user.
        return [int(value) for value in self.lines("/proc/stat")[0].split()[1:9]]

    def written(self):
        rows = (line.split() for line in self.lines("/proc/diskstats") if line)
        return {row[2]: int(row[9]) * 512 for row in rows}

    def received(self, interface):
        for line in self.lines("/proc/net/dev")[2:]:
            name, values = line.split(":")
            if name.strip() == interface:
                return int(values.split()[0])
        raise KeyError(interface)

    def arc(self):
        rows = (
            line.split()
            for line in self.lines("/proc/spl/kstat/zfs/arcstats")[2:]
            if line
        )
        return {row[0]: int(row[2]) for row in rows}

    def flags(self, name):
        rows = (line.split() for line in self.lines(name) if line)
        return {row[0]: row[1:] for row in rows}

    def memory(self):
        rows = (line.split() for line in self.lines("/proc/meminfo") if line)
        return {row[0].rstrip(":"): int(row[1]) * 1024 for row in rows}

    def avg10(self, kind):
        line = self.lines(f"/proc/pressure/{kind}")[0]
        return float(re.search(r"avg10=([0-9.]+)", line)[1])


def busy(before, after):
    delta = [new - old for old, new in zip(before.ticks(), after.ticks(), strict=True)]
    return (sum(delta) - delta[3] - delta[4]) / sum(delta)


def check_report(report):
    with expect("unexpected phases"):
        equal([phase["name"] for phase in report["phases"]], PHASES)
        phases = {
            name: (Reading(phase["before"]), Reading(phase["after"]))
            for name, phase in by_name(report["phases"]).items()
        }

    with expect("four CPUs"):
        equal(report["cpus"], 4)

    with expect("every source readable without groups"):
        for name, readings in phases.items():
            for reading in readings:
                for file, result in reading.files.items():
                    assert result["exit"] == 0 and result["stderr"] == "", (
                        name,
                        file,
                        result,
                    )

    with expect("monotonic readings"):
        assert all(
            after.uptime() > before.uptime() for before, after in phases.values()
        )

    with expect("one busy CPU of four is about 25 percent"):
        share = busy(*phases["cpu"])
        assert 0.2 < share < 0.35, share

    with expect("idle stays below 10 percent"):
        share = busy(*phases["idle"])
        assert share < 0.1, share

    with expect("diskstats sectors are 512 bytes"):
        before, after = phases["raw-disk"]
        equal(after.written()["vdd"] - before.written()["vdd"], 33554432)

    with expect("partitions repeat their disk's I/O"):
        before, after = (reading.written() for reading in phases["pool"])
        equal(after["vdb1"] - before["vdb1"], after["vdb"] - before["vdb"])
        assert after["vdb"] > before["vdb"]

    idle = phases["idle"][0]
    with expect("a zvol is a separate stacked row"):
        assert "zd0" in idle.written()

    with expect("/sys/block lists whole devices, removable and with hardware"):
        blocks = idle.flags("/sys/block")
        equal(
            [blocks[name] for name in ("vdb", "zd0", "fd0", "sr0")],
            [["0", "1"], ["0", "0"], ["1", "1"], ["1", "1"]],
        )
        assert "vdb1" not in blocks

    with expect("only the network card has hardware"):
        links = idle.flags("/sys/class/net")
        equal([links["lo"], links["br0"]], [["0"], ["0"]])
        assert ["1"] in links.values()

    with expect("the ARC counts as memory that is not available"):
        before, after = phases["pool"]
        memory = [reading.memory() for reading in (before, after)]
        assert all(0 < m["MemAvailable"] < m["MemTotal"] for m in memory)
        grown = after.arc()["size"] - before.arc()["size"]
        lost = memory[0]["MemAvailable"] - memory[1]["MemAvailable"]
        assert grown / 2 < lost, (grown, lost)

    with expect("loopback counts payload plus headers"):
        before, after = phases["loopback"]
        received = after.received("lo") - before.received("lo")
        assert 16777216 <= received < 18000000, received

    with expect("ARC grows with pool reads"):
        before, after = phases["pool"]
        assert after.arc()["size"] > before.arc()["size"] + 200000000

    with expect("ARC target and maximum"):
        arc = idle.arc()
        assert arc["c"] > 0 and arc["c_max"] >= arc["c"]

    with expect("pressure averages"):
        assert all(idle.avg10(kind) >= 0 for kind in ("cpu", "memory", "io"))
