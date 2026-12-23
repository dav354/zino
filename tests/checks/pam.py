"""PAM probes, the in-tree binding and HTTP access with real accounts."""

from . import equal, expect


def check_report(report):
    with expect("no generated password in the journal"):
        assert report["secrets_in_journal"] is False and report["probes"]

    with expect("the binding answers as documented"):
        assert report["binding"]
        for probe in report["binding"]:
            assert probe["output"].startswith(probe["expected"]), probe

    with expect("every access scenario ran"):
        equal(
            [(a["caller"], a["scenario"]) for a in report["access"]],
            [
                ("locked", "denied"),
                ("expired", "denied"),
                ("stale", "denied"),
                ("alice", "unavailable"),
                ("alice", "idle"),
                ("alice", "lifetime"),
                ("alice", "logout"),
            ],
        )

    with expect("a hanging PAM module does not keep zfsui from stopping"):
        code, seconds = report["hanging"]
        equal(code, 0)
        assert seconds < 15, seconds
