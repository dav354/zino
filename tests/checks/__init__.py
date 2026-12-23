"""Checks shared by live guest reports and saved fixtures. Standard library only."""

import json
import linecache
import re
from contextlib import contextmanager


class CheckFailed(Exception):
    """An observation differs from the documented one. `reason` is stable for tests."""

    def __init__(self, reason, detail=""):
        super().__init__(f"{reason}: {detail}" if detail else reason)
        self.reason = reason


@contextmanager
def expect(reason):
    """Turn a failed assert, or a missing or malformed value, into one named failure."""
    try:
        yield
    except CheckFailed:
        raise
    except (
        AssertionError,
        AttributeError,
        LookupError,
        TypeError,
        ValueError,
    ) as error:
        trace = error.__traceback__
        # The frame below this one is the check that opened the block.
        trace = trace.tb_next or trace
        code = trace.tb_frame.f_code
        line = linecache.getline(code.co_filename, trace.tb_lineno).strip()
        raise CheckFailed(
            reason, f"line {trace.tb_lineno}: {line} {error!r}"
        ) from error


def equal(actual, wanted):
    assert actual == wanted, f"got {actual!r}, wanted {wanted!r}"


def decode(text, reason="invalid JSON"):
    try:
        return json.loads(text)
    except ValueError as error:
        raise CheckFailed(reason, str(error)) from error


def check_versions(stdout):
    """Both parts of OpenZFS as `zfs version -j` names them."""
    document = decode(stdout)
    equal(document["output_version"]["command"], "zfs version")
    equal(document["zfs_version"].keys(), {"userland", "kernel"})
    assert re.fullmatch(r"zfs-[0-9]\S+", document["zfs_version"]["userland"])
    assert re.fullmatch(r"zfs-kmod-[0-9]\S+", document["zfs_version"]["kernel"])


def by_name(probes, key="name"):
    named = {probe[key]: probe for probe in probes}
    assert len(named) == len(probes), "duplicate names"
    return named


class Probes:
    """Native commands by name, with the questions every probe report answers."""

    def __init__(self, probes):
        self.by_name = by_name(probes)

    def __getitem__(self, name):
        return self.by_name[name]

    def out(self, name):
        return self[name]["stdout"]

    def err(self, name):
        return self[name]["stderr"]

    def datasets(self, name):
        return decode(self.out(name))["datasets"]

    def prop(self, name, dataset, key):
        return self.datasets(name)[dataset]["properties"][key]

    def succeed(self, *names):
        for name in names:
            assert self[name]["exit"] == 0, f"{name}: {self[name]}"

    def refuse(self, *names, code=1):
        """Refused with this exit code and a reason on stderr."""
        for name in names:
            assert self[name]["exit"] == code and self.err(name), (
                f"{name}: {self[name]}"
            )
