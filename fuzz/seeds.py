#!/usr/bin/env python3
"""Fill the corpora from recorded output and from the example requests in protocol.jsonl."""

import hashlib
import json
from pathlib import Path

FUZZ = Path(__file__).parent
FIXTURES = FUZZ.parent / "tests" / "fixtures"


def seed(target: str, text: str) -> None:
    folder = FUZZ / "corpus" / target
    folder.mkdir(parents=True, exist_ok=True)
    data = text.encode()
    (folder / hashlib.sha1(data).hexdigest()).write_bytes(data)


def probes(node):
    """Every recorded command in a report, however deep."""
    if isinstance(node, dict) and "argv" in node and "stdout" in node:
        yield node
    elif isinstance(node, (dict, list)):
        for child in node.values() if isinstance(node, dict) else node:
            yield from probes(child)


def native(argv: list[str], stdout: str) -> None:
    """The first line is the command without its options, as the target expects it."""
    program = Path(argv[0]).name
    name = f"{program} {argv[1]}" if program in ("zfs", "zpool") else program
    # The long outputs only repeat themselves, and small inputs are fast.
    seed("native", name + "\n" + "".join(stdout.splitlines(keepends=True)[:99]))


shares: dict[tuple[Path, str], dict[str, str]] = {}
for path in sorted(FIXTURES.rglob("*.json")):
    report = json.loads(path.read_text())
    if "output_version" in report:
        native(report["output_version"]["command"].split(), json.dumps(report))
    for probe in probes(report):
        if probe["exit"] == 0:
            native(probe["argv"], probe["stdout"])
        if path.name == "shares.json":
            stage, _, name = probe["name"].partition("-")
            shares.setdefault((path, stage), {})[name] = probe["stdout"]
for stage in shares.values():
    if "active" in stage:
        parts = ("exports", "zino-exports", "active", "samba", "zino-samba")
        seed("shares", "\0".join(stage[part] for part in parts))

for line in (FUZZ / "protocol.jsonl").read_text().splitlines():
    request, answer = json.loads(line)
    seed("request", json.dumps(request) + "\n")
    seed("reply", json.dumps(request) + "\n" + json.dumps(answer) + "\n")
    if "exports" in request.get("op", ""):
        plan = request["op"]["exports"]
        odd = [{**export, "path": "/mnt/\u00a0é (1)"} for export in plan["after"]]
        steps = [plan["after"], plan["after"] + odd]
        seed("exports", json.dumps(steps, ensure_ascii=False))

# Nothing recorded these.
host = '[appearance]\ntheme = "dracula"\ntext_size = "small"\n'
person = '# mine\n[appearance]\ntheme = "dark" # quiet\n[host]\nfavorites = ["zfs_arc_max"]\n'
for text in (person, 'appearance = { theme = "x" }\n', "host.favorites = []\n"):
    seed("settings", host + "\0" + text)
smart = {
    "smartctl": {"exit_status": 0},
    "smart_support": {"available": True, "enabled": True},
    "smart_status": {"passed": True},
    "serial_number": "x",
    "temperature": {"current": 36},
    "ata_smart_attributes": {
        "table": [
            {
                "id": 5,
                "name": "Reallocated_Sector_Ct",
                "value": 100,
                "worst": 98,
                "thresh": 10,
                "when_failed": "now",
                "raw": {"string": "0"},
            }
        ]
    },
    "ata_smart_self_test_log": {
        "standard": {
            "table": [
                {
                    "type": {"string": "Short offline"},
                    "status": {"string": "Completed", "passed": True},
                    "lifetime_hours": 7,
                }
            ]
        }
    },
    "nvme_self_test_log": {
        "table": [
            {
                "self_test_code": {"string": "Short"},
                "self_test_result": {"value": 0, "string": "Completed"},
                "power_on_hours": 7,
            }
        ]
    },
    "nvme_smart_health_information_log": {"data_units_written": 7, "media_errors": 0},
}
native(["smartctl"], json.dumps(smart))
units = [{"unit": "zfs-scrub@tank.service", "active": "active"}]
native(["systemctl"], json.dumps(units))
client = """clientid: 0x3168e346b2d6c6b
address: "10.20.0.133:770"
status: confirmed
name: "Linux NFSv4.2 client"
minor version: 2
"""
seed("native", "nfsd\n16\n\0+3 +4 -4.0 +4.1 +4.2\n\0" + client)
conf = "# Written by Zino. It does not touch this file after a change by hand.\n"
conf += "[nfsd]\nthreads=8\nvers3=n\nvers4.0=n\nvers4.1=y\nvers4.2=y\n"
lines = "# Written by Zino. It does not touch this file after a change by hand.\n"
lines += 'options zfs zfs_txg_timeout=9\noptions zfs zio_taskq_read="b c"\n'
other = "options zfs zfs_txg_timeout=8 \\\n  zfs_arc_max=1\ninstall zfs /bin/true\n"
answer = 'insmod /lib/zfs.ko zfs_txg_timeout=8 zfs_txg_timeout=9 zio_taskq_read="b c"\n'
command_line = 'quiet zfs.zfs_txg_timeout=3 zfs.zio_taskq_read="d e"'
seed("native", "modprobe.d\n" + "\0".join((other, lines, other, command_line, answer)))
later = '[ NFSD ]\nThreads = "9"\nvers4=no\n'
seed("native", "\0".join(("nfs.conf\n[nfsd]\n# threads=16\n", conf, later)))
native(["getent"], "root:x:0:0:root:/root:/bin/sh\nben:x:1001:100::/home/ben:/bin/sh\n")

log = """2026-12-30T20:15:00Z person=anna op=dataset.set dataset=tank/my\\x20data property=atime result=done
zino: cannot listen on 192.168.1.20:8080: Address already in use, see /srv/anna and https://nas.example
Started zfs-scrub@tank.service, tank/media@a,b with 14328945238945234
"""
seed(
    "report",
    "\0".join(("anna\ntank/my data\nnas", "--datasets 'tank/my data' --share", log)),
)
