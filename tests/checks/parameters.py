"""Module parameters, their meaning and the files that set them, as an account without rights reads them."""

import re

from . import Probes, by_name, equal, expect


def check_report(report):
    probes = Probes(report["probes"])
    with expect("every probe succeeds without rights"):
        probes.succeed(*probes.by_name)

    with expect("parameters with a value and a mode"):
        parameters = by_name(report["parameters"])
        assert len(parameters) > 300, len(parameters)
        assert {p["mode"] for p in parameters.values()} == {"644", "444"}
        equal(parameters["spa_config_path"]["mode"], "444")
        assert "[" in parameters["zfs_vdev_raidz_impl"]["value"]

    with expect("a meaning for every parameter"):
        meanings = {
            line.split(":")[0] for line in probes.out("meaning").splitlines() if line
        }
        equal(parameters.keys() - meanings, set())

    with expect("both limits of the ARC"):
        equal(
            re.findall(r"^(\S+) +4 +\d+$", probes.out("limits"), re.M),
            ["c", "c_min", "c_max"],
        )

    with expect("modprobe names the options that would count"):
        equal(probes.out("effective"), probes.out("effective-root"))
        options = probes.out("effective").splitlines()[-1]
        assert re.match(r"insmod \S+/zfs\.ko\S* ", options), options
        assert "zfs_txg_timeout=10" in options and "zfs_txg_timeout=11" in options
        assert "spa_slop_shift" not in options and "zfs_txg_timeout=9" not in options
