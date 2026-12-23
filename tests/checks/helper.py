"""The foreground helper lab.

What sudo passes, who reaches the socket, and which scrub and TRIM commands need root.
"""

from . import Probes, equal, expect


def environment(probe):
    return dict(
        line.split("=", 1) for line in probe["stdout"].splitlines() if "=" in line
    )


def check_report(report):
    alice = str(report["alice"])
    with expect("expected 16 zpool and 6 socket probes"):
        equal([len(report["zpool"]), len(report["socket"])], [16, 6])
        sudo, socket, zpool = (
            Probes(report[name]) for name in ("sudo", "socket", "zpool")
        )

    with expect("no probe hit its 30 s limit"):
        for probe in report["sudo"] + report["socket"] + report["zpool"]:
            assert probe["exit"] != 124, probe

    with expect("sudo names the invoking account"):
        env = environment(sudo["sudo-env"])
        equal(
            [env["SUDO_UID"], env["SUDO_USER"], env["USER"]], [alice, "alice", "root"]
        )

    with expect("sudo runs as root"):
        equal(sudo.out("sudo-uid"), "0\n")

    with expect("a full sudo rule lets the caller set variables, even SUDO_UID"):
        equal(environment(sudo["sudo-inject"])["ZFSUI_EVIL"], "1")
        equal(environment(sudo["sudo-forge"])["SUDO_UID"], "1002")

    with expect("a narrow rule allows its command only"):
        assert sudo["sudo-narrow"]["exit"] == 0
        assert sudo["sudo-narrow-other"]["exit"] != 0

    with expect("a narrow rule refuses caller variables"):
        assert sudo["sudo-narrow-inject"]["exit"] != 0
        assert sudo["sudo-narrow-forge"]["exit"] != 0

    with expect("socket directory and file"):
        equal(socket.out("socket-stat"), "755 root root\n600 alice root\n")

    with expect("the operator connects"):
        equal(socket.out("connect-alice"), "accepted\n")

    with expect("other accounts cannot connect"):
        assert socket["connect-bob"]["exit"] != 0
        assert "Permission denied" in socket.out("connect-bob")

    with expect("the operator cannot replace the socket"):
        assert socket["replace-alice"]["exit"] != 0

    with expect("root connects but SO_PEERCRED says uid 0"):
        equal(socket.out("connect-root"), "refused\n")
        assert "peer uid=0" in report["server"]

    with expect("the socket is removed on exit"):
        equal(socket["socket-gone"]["exit"], 0)

    with expect("the operator cannot scrub or trim without root"):
        assert zpool["scrub-alice"]["exit"] != 0 and zpool["trim-alice"]["exit"] != 0
        equal(zpool["status-alice"]["exit"], 0)

    def scan(name):
        return zpool[name]["after"]["scan"]

    with expect("scrub transitions"):
        start, resume = scan("scrub-start"), scan("scrub-resume")
        equal([start["state"], start["scrub_pause"]], ["SCANNING", "0"])
        assert scan("scrub-pause")["scrub_pause"] != "0"
        equal([resume["scrub_pause"], resume["start_time"]], ["0", start["start_time"]])
        equal(scan("scrub-stop")["state"], "CANCELED")

    with expect("refused scrub requests"):
        for name in (
            "scrub-stop-idle",
            "scrub-again",
            "scrub-pause-again",
            "option-pool",
        ):
            assert zpool[name]["exit"] != 0, name

    with expect("TRIM transitions"):
        for name, state in (
            ("trim-start", "ACTIVE"),
            ("trim-suspend", "SUSPENDED"),
            ("trim-resume", "ACTIVE"),
            ("trim-cancel", "CANCELED"),
        ):
            states = {disk["trim_state"] for disk in zpool[name]["after"]["trim"]}
            equal((name, states), (name, {state}))

    with expect("cancelling an idle TRIM fails"):
        assert zpool["trim-cancel-idle"]["exit"] != 0
