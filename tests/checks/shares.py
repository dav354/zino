"""What Samba, the NFS server and OpenZFS say about their shares in the Debian guest."""

from . import Probes, equal, expect

PHASES = ("running", "drifted", "stopped")


def check_report(report):
    p = Probes(report["probes"])

    with expect("both servers and every source readable without root"):
        p.succeed("programs")
        # `exportfs` reports success and an empty list instead of the missing permission.
        equal([p["exports-root"]["exit"], p.out("exports-root")], [0, ""])
        assert "Permission denied" in p.err("exports-root")
        for phase in PHASES:
            for name in ("exports", "zfs-exports", "zino-exports", "active", "nfsd"):
                p.succeed(f"{phase}-{name}")
            for name in ("samba", "zino-samba", "datasets", "sharing"):
                assert p[f"{phase}-{name}"]["exit"] == 0

    def active(phase):
        lines = p.out(f"{phase}-active").splitlines()
        return sorted(line.split("(")[0] for line in lines)

    media = ["/srv/media\t10.20.0.0/24", "/srv/media\t10.99.0.0/16"]
    space = "/srv/with\\040space\t*"
    with expect("the server lists saved exports, also from sharenfs"):
        found = active("running")
        assert {*media, space, "/srv/both\t10.0.0.0/8"} <= set(found)
        assert "/srv/native\t10.20.0.0/24" in found
        assert "/srv/native 10.20.0.0/24(" in p.out("running-zfs-exports")

    with expect("a saved export is not active, and an active one need not be saved"):
        found = active("drifted")
        assert "/srv/docs\t10.2.2.2" in found and "/srv/docs\t10.1.1.1" not in found
        assert "10.1.1.1" in p.out("drifted-exports")

    with expect("stopping the servers clears the table and the process ID"):
        equal(active("stopped"), [])
        equal([p[f"{phase}-smbd"]["exit"] for phase in PHASES], [0, 0, 1])

    with expect("the statistics count no thread of a stopped server"):
        # They outlive it, so their presence says nothing.
        lines = [p.out(f"{phase}-nfsd").splitlines() for phase in PHASES]
        threads = [line for found in lines for line in found if line.startswith("th ")]
        equal([line.split()[1] == "0" for line in threads], [False, False, True])

    with expect("testparm merges the included file and does not list sharesmb"):
        merged = p.out("running-samba")
        assert "[docs]" in merged and "[byhand]" in merged
        assert "tank_native" not in merged
