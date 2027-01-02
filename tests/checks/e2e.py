"""What a browser scenario may leave behind: exact commands, properties and log entries."""

import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

from . import equal, expect

TESTS = Path(__file__).resolve().parent.parent


def lines(text):
    return [line for line in text.splitlines() if line]


@dataclass
class Expected:
    """Storage writes in order, and entries the helper must have logged."""

    writes: list = field(default_factory=list)
    properties: list = field(default_factory=list)
    features: list = field(default_factory=list)
    # Only where OpenZFS has them, from 2.4 on.
    newer: list = field(default_factory=list)
    logged: list = field(default_factory=list)
    # Entries whose number matters.
    counted: dict = field(default_factory=dict)
    server_restarts: int = 0
    helper_stops: int = 1
    # Whether `serve` asks somebody over the network.
    outgoing: bool = False


def activated(feature):
    return [f"< tank\t{feature}\tenabled\tlocal", f"> tank\t{feature}\tactive\tlocal"]


EXPECTED = {
    "explorer": Expected(server_restarts=3, helper_stops=0),
    "maintenance": Expected(
        writes=lines("""
zpool scrub -- tank
zpool scrub -p -- tank
zpool scrub -p -- tank
zpool scrub -- tank
zpool scrub -s -- tank
zpool trim -- tank
zpool trim -s -- tank
zpool trim -- tank
zpool trim -c -- tank
zpool scrub -e -- worn
"""),
        logged=lines("""
op=scrub.start pool=tank result=done
op=scrub.pause pool=tank result=done
op=scrub.stop pool=tank result=done
op=trim.start pool=tank result=done
op=trim.suspend pool=tank result=done
op=trim.cancel pool=tank result=done
refused peer uid=0
op=scrub.start pool=tank result=read_only
op=scrub.errors pool=worn result=done
"""),
        helper_stops=4,
    ),
    "datasets": Expected(
        writes=lines("""
zfs snapshot -- tank/media/photos@single
zfs snapshot -- tank/media@browser tank/media/photos@browser
zfs inherit -- compression tank/media
zfs set -- quota=none tank/media
zfs set -- atime=off tank/media/photos
zfs set -- sync=disabled tank/media/photos
zfs create -o atime=off -o recordsize=1048576 -- tank/media/films
zfs set -- recordsize=8388608 tank/media/films
zfs inherit -r -- atime tank/media
zfs create -V 16777216 -b 16384 -- tank/media/vm-disk
zfs clone -- tank/media@browser tank/media/check
"""),
        properties=lines("""
< tank/media\tcompression\tzstd\tlocal
< tank/media\tquota\t128M\tlocal
> tank/media\tquota\tnone\tlocal
> tank/media/photos\tatime\toff\tlocal
> tank/media/photos\tsync\tdisabled\tlocal
> tank/media/films\trecordsize\t1M\tlocal
> tank/media/films\tatime\toff\tlocal
< tank/media/films\trecordsize\t1M\tlocal
> tank/media/films\trecordsize\t8M\tlocal
< tank/media/films\tatime\toff\tlocal
< tank/media/photos\tatime\toff\tlocal
> tank/media/vm-disk\tvolsize\t16M\tlocal
> tank/media/vm-disk\trefreservation\t18M\tlocal
"""),
        features=activated("feature@livelist"),
        logged=lines("""
op=dataset.snapshot dataset=tank/media targets=2 result=done
op=dataset.snapshot dataset=tank/media/photos targets=1 result=done
op=dataset.inherit dataset=tank/media property=compression result=done
op=dataset.set dataset=tank/media property=quota result=done
op=dataset.set dataset=tank/media/photos property=atime result=done
op=dataset.set dataset=tank/media/photos property=sync result=done
op=dataset.create dataset=tank/media/films type=filesystem result=done
op=dataset.set dataset=tank/media/films property=recordsize result=done
op=dataset.reset dataset=tank/media property=atime result=done
op=dataset.create dataset=tank/media/vm-disk type=volume result=done
op=dataset.create dataset=tank/media/too-large type=volume result=command_failed
op=dataset.clone snapshot=tank/media@browser target=tank/media/check result=done
op=dataset.scope result=done
"""),
    ),
    "socket": Expected(
        writes=["zfs snapshot -- tank/media@tunnel"],
        logged=["op=dataset.snapshot dataset=tank/media targets=1 result=done"],
        server_restarts=1,
    ),
    "mountpoint": Expected(
        writes=lines("""
zfs set -- mountpoint=/mnt/new/deep tank/media/move
zfs set -- mountpoint=/mnt/empty tank/media/move
zfs inherit -- mountpoint tank/media/move
zfs create -o mountpoint=/mnt/films -- tank/media/films
"""),
        properties=lines("""
> tank/media/move\tmountpoint\t/mnt/new/deep\tlocal
< tank/media/move\tmountpoint\t/mnt/new/deep\tlocal
> tank/media/move\tmountpoint\t/mnt/empty\tlocal
< tank/media/move\tmountpoint\t/mnt/empty\tlocal
> tank/media/films\tmountpoint\t/mnt/films\tlocal
"""),
        logged=lines("""
op=dataset.mountpoint dataset=tank/media/move result=mountpoint_in_use
op=dataset.mountpoint dataset=tank/media/move result=unsafe_mountpoint
op=dataset.mountpoint dataset=tank/media/move result=in_use
op=dataset.create dataset=tank/media/films type=filesystem result=unsafe_mountpoint
"""),
        counted={"op=dataset.mountpoint dataset=tank/media/move result=done": 3},
    ),
    "lifecycle": Expected(
        writes=lines("""
zfs destroy -r -- tank/media/old
zfs destroy -r -- tank/media@clean
zfs destroy -- tank/media/many@a,c
zfs rollback -- tank/media/docs@latest
zfs rollback -r -- tank/media/docs@before
zfs rollback -- tank/media/scripted@first
zfs destroy -r -- tank/media/scripted
"""),
        logged=lines("""
op=dataset.restore_preview result=target_not_writable
op=dataset.destroy target=tank/media/old result=done
op=dataset.destroy target=tank/media@clean result=done
op=dataset.destroy target=tank/media/many@a,c result=done
op=dataset.rollback target=tank/media/docs@latest result=done
op=dataset.rollback target=tank/media/docs@before result=done
op=dataset.destroy target=tank/media/busy result=command_failed
op=dataset.rollback target=tank/media/scripted@first result=done
op=dataset.destroy target=tank/media/scripted result=done
"""),
        counted={
            "op=dataset.compare dataset=tank/media/docs result=done": 2,
            "op=dataset.compare dataset=tank/media/scripted result=done": 2,
            "op=dataset.restore result=done": 4,
        },
    ),
    "keys": Expected(
        writes=lines("""
zfs create -o encryption=on -o keyformat=passphrase -o keylocation=prompt -- tank/media/private
zfs unload-key -- tank/media/private
zfs load-key -- tank/media/private
zfs change-key -o keyformat=passphrase -o keylocation=prompt -- tank/media/private
zfs unload-key -- tank/media/private
zfs load-key -- tank/media/private
zfs unload-key -- tank/media/private
zfs load-key -- tank/media/private
zfs load-key -L file://validated -- tank/media/key-file
zfs unload-key -- tank/media/private
zfs load-key -- tank/media/private
"""),
        properties=["> tank/media/private\tkeylocation\tprompt\tlocal"],
        features=activated("feature@encryption"),
        logged=lines("""
op=dataset.create dataset=tank/media/private type=filesystem result=done
op=dataset.unload-key dataset=tank/media/private result=key_unchanged
op=dataset.change-key dataset=tank/media/private result=done
op=dataset.load-key dataset=tank/media/key-file result=unsafe_key_file
op=dataset.load-key dataset=tank/media/key-file result=done
op=dataset.load-key dataset=tank/media/private result=key_partly_applied
"""),
        counted={
            "op=dataset.load-key dataset=tank/media/private result=key_unchanged": 2
        },
    ),
    # A refusal, a stop, two stale copies and a completed swap, then a new compression.
    "files": Expected(
        writes=lines("""
zfs create -o canmount=noauto -o mountpoint=/run/zino/copy/JOB -o recordsize=1048576 -o casesensitivity=sensitive -o normalization=none -o utf8only=off -o acltype=posix -o compression=off -o quota=104857600 -- tank/media/library-new
zfs destroy -r -- tank/media/library-new
zfs create -o canmount=noauto -o mountpoint=/run/zino/copy/JOB -o recordsize=1048576 -o casesensitivity=sensitive -o normalization=none -o utf8only=off -o acltype=posix -o compression=off -o quota=104857600 -- tank/media/library-new
zfs destroy -r -- tank/media/library-new
zfs create -o canmount=noauto -o mountpoint=/run/zino/copy/JOB -o recordsize=1048576 -o casesensitivity=sensitive -o normalization=none -o utf8only=off -o acltype=posix -o compression=off -o quota=104857600 -- tank/media/library-new
zfs destroy -r -- tank/media/library-new
zfs create -o canmount=noauto -o mountpoint=/run/zino/copy/JOB -o recordsize=1048576 -o casesensitivity=sensitive -o normalization=none -o utf8only=off -o acltype=posix -o compression=off -o quota=104857600 -- tank/media/library-new
zfs set -- canmount=noauto tank/media/library
zfs rename -- tank/media/library tank/media/library-old
zfs rename -- tank/media/library-new tank/media/library
zfs inherit -- mountpoint tank/media/library
zfs set -- canmount=on tank/media/library
zfs set -- compression=zstd tank/media/library
"""),
        properties=lines("""
> tank/media/library-new\tquota\t100M\tlocal
> tank/media/library-new\trecordsize\t1M\tlocal
> tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
> tank/media/library-new\tcompression\toff\tlocal
> tank/media/library-new\tcanmount\tnoauto\tlocal
> tank/media/library-new\tacltype\tposix\tlocal
< tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
> tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
< tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
> tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
< tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
> tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
> tank/media/library\trecordsize\t1M\tlocal
> tank/media/library\tcanmount\ton\tlocal
< tank/media/library-new\tquota\t100M\tlocal
< tank/media/library-new\trecordsize\t1M\tlocal
< tank/media/library-new\tmountpoint\t/run/zino/copy/JOB\tlocal
< tank/media/library-new\tcompression\toff\tlocal
< tank/media/library-new\tcanmount\tnoauto\tlocal
< tank/media/library-new\tacltype\tposix\tlocal
> tank/media/library-old\tquota\t100M\tlocal
> tank/media/library-old\tcompression\toff\tlocal
> tank/media/library-old\tcanmount\tnoauto\tlocal
> tank/media/library-old\tacltype\tposix\tlocal
< tank/media/library\tcompression\toff\tlocal
> tank/media/library\tcompression\tzstd\tlocal
"""),
        features=activated("feature@large_blocks"),
        newer=activated("feature@physical_rewrite"),
        logged=lines("""
job dataset=tank/media/library result=in_use
job dataset=tank/media/library result=stopped
job dataset=tank/media/library result=stale
job dataset=tank/media/library result=done
op=dataset.stop_job dataset=tank/media/library result=done
op=dataset.set dataset=tank/media/library property=compression result=done
"""),
        counted={
            "op=dataset.copy dataset=tank/media/library result=done": 5,
            "job dataset=tank/media/library result=stale": 2,
        },
    ),
    # The three interrupted snapshots end inside a harness step; the browser checks them.
    "interruption": Expected(
        counted={
            "op=dataset.snapshot dataset=tank/media/photos targets=1 result=busy": 3
        },
        helper_stops=0,
    ),
    # Restarts by systemd itself are not counted.
    "service": Expected(server_restarts=5, helper_stops=2),
    "nfs": Expected(
        writes=lines("""
zfs set -- setuid=off devices=off tank/media/photos
zfs set -- setuid=on devices=on tank/media/photos tank/media/photos/raw
zfs set -- setuid=off devices=off tank/media/photos tank/media/photos/raw
zfs set -- acltype=posix tank/media/photos
zfs unload-key -- tank/media/locked
zfs load-key -L file://validated -- tank/media/locked
zfs load-key -L file://validated -- tank/media/native
"""),
        properties=lines("""
> tank/media/photos\tdevices\toff\tlocal
> tank/media/photos\tsetuid\toff\tlocal
< tank/media/photos\tdevices\toff\tlocal
< tank/media/photos\tsetuid\toff\tlocal
> tank/media/photos\tdevices\ton\tlocal
> tank/media/photos\tsetuid\ton\tlocal
> tank/media/photos/raw\tdevices\ton\tlocal
> tank/media/photos/raw\tsetuid\ton\tlocal
< tank/media/photos\tdevices\ton\tlocal
< tank/media/photos\tsetuid\ton\tlocal
< tank/media/photos/raw\tdevices\ton\tlocal
< tank/media/photos/raw\tsetuid\ton\tlocal
> tank/media/photos\tdevices\toff\tlocal
> tank/media/photos\tsetuid\toff\tlocal
> tank/media/photos/raw\tdevices\toff\tlocal
> tank/media/photos/raw\tsetuid\toff\tlocal
> tank/media/photos\tacltype\tposix\tlocal
"""),
        logged=lines("""
op=share.directory dataset=tank/media/photos result=done
op=share.exports changes=1 result=export_refused
op=share.exports changes=1 result=done
op=share.exports changes=2 result=done
op=share.nfs_server result=done
op=share.nfs_settings result=settings_refused
"""),
        counted={"op=share.nfs_settings result=done": 3},
    ),
    "sign-in": Expected(
        writes=lines("""
zfs snapshot -- tank/media@by-root
zfs snapshot -- tank/second@by-carol
zfs snapshot -- tank/media@still-carol
"""),
        logged=lines("""
op=sign_in person=root role=administrator result=done
op=sign_in person=carol role=administrator result=done
op=sign_in person=vera role=viewer result=done
op=sign_in person=alice result=sign_in_refused
op=sign_in person=zino result=sign_in_refused
op=sign_in person=locked result=sign_in_refused
op=sign_in person=expired result=sign_in_refused
op=sign_in person=renew result=sign_in_refused
op=sign_in person=carol result=sign_in_refused
person=root op=dataset.snapshot dataset=tank/media targets=1 result=done
person=carol op=dataset.snapshot dataset=tank/second targets=1 result=done
person=carol op=dataset.snapshot dataset=tank/media targets=1 result=done
"""),
        helper_stops=2,
    ),
    "settings": Expected(
        logged=lines("""
person=carol op=settings.save key=Theme result=done
person=carol op=settings.save key=Theme result=settings_unreachable
person=vera op=settings.save key=Theme result=done
person=nohome op=settings.save key=Theme result=settings_unreachable
"""),
    ),
    "provider": Expected(server_restarts=1, outgoing=True),
    "module": Expected(
        logged=lines("""
zfs_sha256_impl=fastest->generic zfs_txg_timeout=5->15 zio_taskq_read=
op=parameters.change zfs_txg_timeout=21->reset result=done
"""),
        counted={"result=parameters_refused": 4},
        server_restarts=1,
        helper_stops=2,
    ),
    "schedules": Expected(
        writes=lines("""
zfs set -- org.debian:periodic-scrub=disable tank
zfs inherit -- org.debian:periodic-scrub tank
zfs set -- org.debian:periodic-scrub=disable tank
zfs inherit -- org.debian:periodic-scrub tank
zfs set -- org.debian:periodic-scrub=disable tank
zfs set -- org.debian:periodic-trim=disable tank
zfs set -- org.debian:periodic-trim=enable tank
zfs set -- org.debian:periodic-trim=disable tank
"""),
        properties=lines("""
> tank\torg.debian:periodic-scrub\tdisable\tlocal
< tank\torg.debian:periodic-scrub\tdisable\tlocal
> tank\torg.debian:periodic-scrub\tdisable\tlocal
< tank\torg.debian:periodic-scrub\tdisable\tlocal
> tank\torg.debian:periodic-scrub\tdisable\tlocal
> tank\torg.debian:periodic-trim\tdisable\tlocal
< tank\torg.debian:periodic-trim\tdisable\tlocal
> tank\torg.debian:periodic-trim\tenable\tlocal
< tank\torg.debian:periodic-trim\tenable\tlocal
> tank\torg.debian:periodic-trim\tdisable\tlocal
"""),
        logged=lines("""
op=schedules.timer pool=tank job=scrub wanted=at:*-*-01\\x2000:00:00 result=done
op=schedules.timer pool=tank job=scrub wanted=at:Mon\\x20*-*-*\\x2000:00:00 result=done
op=schedules.timer pool=tank job=scrub wanted=at:Sat\\x20*-*-*\\x2003:00:00 result=done
op=schedules.timer pool=tank job=scrub wanted=at:Sun\\x20*-*-08..14\\x2000:24:00 result=done
op=schedules.timer pool=tank job=scrub wanted=cron result=done
op=schedules.timer pool=tank job=scrub wanted=off result=done
op=schedules.timer pool=tank job=trim wanted=at:Sat\\x20*-*-*\\x2005:00:00 result=done
op=schedules.timer pool=tank job=trim wanted=cron result=done
op=schedules.timer pool=tank job=trim wanted=off result=done
"""),
        server_restarts=1,
        helper_stops=2,
    ),
    "self-tests": Expected(
        logged=lines(r"""
op=schedules.self_tests pool=drives test=long wanted=at:*-*-15\x2000:00:00 result=done
op=schedules.self_tests pool=drives test=short wanted=at:Mon\x20*-*-01..14,18..31\x2000:00:00 result=done
op=schedules.self_tests pool=drives test=long wanted=at:*-*-20\x2005:00:00 result=done
op=schedules.self_tests disk=ata-QEMU_HARDDISK_zino-ata test=short wanted=off result=done
op=schedules.self_tests disk=ata-QEMU_HARDDISK_zino-ata test=long wanted=off result=done
op=schedules.self_tests pool=many test=long wanted=at:*-*-15\x2000:00:00 result=schedule_refused
op=schedules.self_tests pool=many test=long wanted=at:*-*-15\x2000:00:00 result=schedule_unfinished
op=schedules.self_tests pool=many test=short wanted=at:*-*-08\x2004:00:00 result=done
op=schedules.self_tests pool=many test=long wanted=at:*-*-22\x2004:00:00 result=done
op=schedules.self_tests pool=many test=long wanted=at:*-*-23\x2004:00:00 result=done
op=schedules.self_tests pool=many test=long wanted=off result=done
op=schedules.self_tests pool=many test=short wanted=off result=done
"""),
        server_restarts=1,
        helper_stops=2,
    ),
    "snapshots": Expected(
        logged=lines("""
op=schedules.snapshots dataset=tank/media keep=24h,1d result=schedule_refused
op=schedules.snapshots dataset=tank/media keep=24h,1d result=done
op=schedules.snapshots dataset=tank/media keep=12h,1d result=done
op=schedules.snapshots dataset=tank/media keep=off result=done
op=schedules.snapshots dataset=tank/media/photos keep=24h,2d result=done
op=schedules.snapshots dataset=tank/media/photos keep=off result=done
"""),
        server_restarts=1,
        helper_stops=2,
    ),
    "missing": Expected(server_restarts=3),
    "support": Expected(server_restarts=1),
    # The second command is what the stand-in for a failing `zpool` runs.
    "upgrade": Expected(
        writes=lines("""
zpool upgrade old
zpool set feature@head_errlog=enabled half
"""),
        logged=lines("""
op=pool.upgrade pool=old result=done
op=pool.upgrade pool=half result=command_failed
op=pool.may_upgrade pool=plain result=upgrade_not_granted
"""),
    ),
    "smb": Expected(
        writes=lines("""
zfs create -- tank/media/refused
zfs set -- acltype=posix tank/media/refused
zfs set -- acltype=posix tank/media/photos
zfs create -- tank/media/inbox
zfs set -- acltype=posix tank/media/inbox
zfs set -- acltype=posix tank/media/given
"""),
        properties=lines("""
> tank/media/refused\tacltype\tposix\tlocal
> tank/media/photos\tacltype\tposix\tlocal
> tank/media/inbox\tacltype\tposix\tlocal
> tank/media/given\tacltype\tposix\tlocal
"""),
        logged=lines("""
op=dataset.create dataset=tank/media/refused type=filesystem result=done
op=dataset.create dataset=tank/media/inbox type=filesystem result=done
op=share.directory dataset=tank/media/refused result=done
op=share.directory dataset=tank/media/inbox result=done
op=share.directory dataset=tank/media/given result=done
op=share.connections result=done
op=share.directory dataset=tank/media/photos result=done
op=share.accounts result=done
op=share.account uid=1002 action=set_password result=done
op=share.account uid=1002 action=disable result=done
op=share.account uid=1002 action=enable result=done
op=share.people action=create_account result=done
op=share.people action=create_group result=done
op=share.people action=join result=done
op=dataset.permissions dataset=tank/media/photos result=done
op=share.samba changes=1 result=shares_refused
op=share.samba changes=1 result=done
op=share.samba changes=2 result=done
"""),
    ),
}


def unnumbered(line):
    """A line without the number of the job."""
    return re.sub(r"/run/zino/copy/[0-9]+", "/run/zino/copy/JOB", line)


def command(line):
    """A pool history line without its time and with the validated key descriptor hidden."""
    line = re.sub(r"^> [0-9.:-]+ ", "", unnumbered(line))
    return re.sub(r"file:///proc/[0-9]+/fd/[0-9]+", "file://validated", line)


def check_names():
    """A scenario is guest code, a Playwright file and expected writes under one name."""
    sys.path.append(str(TESTS / "vm/guest"))
    from scenarios import SCENARIOS

    specs = {path.name.split(".")[0] for path in (TESTS / "e2e").glob("*.spec.js")}
    with expect("a browser scenario lacks its Playwright file or expected writes"):
        equal(specs ^ EXPECTED.keys(), set())
    with expect("a browser scenario lacks its guest code or expected writes"):
        equal(SCENARIOS.keys() ^ EXPECTED, set())


def checker(scenario):
    expected = EXPECTED[scenario]

    def check(report):
        check_report(report, expected)

    return check


def check_report(report, expected):
    with expect("Zino ran until it was stopped, and stopped cleanly"):
        assert report["running_until_stop"] is True
        equal(report["exit_after_sigterm"], 0)
        equal(report["restart_exits"], [0] * expected.server_restarts)
        equal(report["helper_exits"], [0] * expected.helper_stops)

    with expect("every harness step ran"):
        equal(report["unused_steps"], [])

    with expect("only Zino's reviewed commands changed storage"):
        equal(report["drift"], [])
        assert report["storage_unchanged"] is True
        equal([command(line) for line in report["allowed_writes"]], expected.writes)
        changed = [unnumbered(line) for line in report["allowed_properties"]]
        equal(changed, expected.properties)
        features = [f for f in report["allowed_features"] if f not in expected.newer]
        equal(features, expected.features)

    with expect("no watched file changed"):
        equal(report["changed_files"], [])

    with expect("no secret was logged"):
        assert report["password_logged"] is False and report["key_logged"] is False

    with expect("Zino connects only to a provider that the scenario has"):
        assert report["traced_calls"] > 0
        equal(report["outgoing"] > 0, expected.outgoing)

    with expect("the helper logged each operation"):
        log = report["helper_log"]
        equal([entry for entry in expected.logged if entry not in log], [])
        for entry, count in expected.counted.items():
            equal((entry, log.count(entry)), (entry, count))
