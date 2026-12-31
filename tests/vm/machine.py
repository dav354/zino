#!/usr/bin/env python3
"""A lasting test machine with pools, shares and people to try Zino by hand.

`up` creates the machine if it is missing, starts it, then builds and installs the working tree.
Only 127.0.0.1 reaches it. Everything lives in .cache/machine of the main checkout.
"""

import argparse
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from capture import REPO, cache_directory, cache_lock, prepared_image, run

HOME = cache_directory() / "machine"
DISKS = HOME / "disks"
KEY = HOME / "key"
SSH_PORT = 18022
# The same inside and outside, because Zino checks the Host header.
WEB_PORT = 18080
FORWARD_PORT = 18081
CPUS = min(8, os.cpu_count() or 1)
SNAPSHOT = "fresh"
HDD = "scsi-hd,bus=scsi.0,rotation_rate=7200"
SSD = "scsi-hd,bus=scsi.0,rotation_rate=1"
# Name, which is also the serial number, and the device.
POOL_DISKS = {
    **{f"TANK-HDD-0{number}": HDD for number in range(1, 7)},
    "TANK-SPARE-01": HDD,
    "TANK-LOG-01": SSD,
    "TANK-CACHE-01": SSD,
    "FAST-NVME-01": "nvme",
    "FAST-NVME-02": "nvme",
    "BACKUP-HDD-01": HDD,
    "BACKUP-HDD-02": HDD,
    "ARCHIVE-HDD-01": "ide-hd,bus=ahci.0",
}


def ssh_command(*command):
    options = {
        "IdentitiesOnly": "yes",
        "IdentityAgent": "none",
        "ControlPath": "none",
        "ConnectTimeout": "5",
        "LogLevel": "ERROR",
        "StrictHostKeyChecking": "accept-new",
        "UserKnownHostsFile": HOME / "known_hosts",
    }
    flags = [
        part for name, value in options.items() for part in ("-o", f"{name}={value}")
    ]
    login = ("-p", str(SSH_PORT), "debian@127.0.0.1")
    return ["ssh", "-F", "/dev/null", "-i", str(KEY), *flags, *login, *command]


def guest(command, **options):
    subprocess.run(ssh_command(command), check=True, **options)


def process():
    """The number in the file, if it still belongs to this machine."""
    try:
        pid = int((HOME / "pid").read_text())
        arguments = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    except (FileNotFoundError, ProcessLookupError):
        return None
    return pid if b"zino-machine" in arguments else None


def start():
    if process():
        return
    for port in (SSH_PORT, WEB_PORT):
        with socket.socket() as probe:
            if probe.connect_ex(("127.0.0.1", port)) == 0:
                sys.exit(f"Another program uses port {port}.")
    network = "user,model=virtio-net-pci"
    for outside, inside in ((SSH_PORT, 22), (WEB_PORT, FORWARD_PORT)):
        network += f",hostfwd=tcp:127.0.0.1:{outside}-:{inside}"
    devices = []
    for name, device in {"system": "virtio-blk-pci,bootindex=1", **POOL_DISKS}.items():
        drive = (
            f"file={DISKS / name}.qcow2,format=qcow2,if=none,id={name},discard=unmap"
        )
        serial = "" if name == "system" else f",serial={name}"
        devices += ["-drive", drive, "-device", f"{device},drive={name}{serial}"]
    # Only the first boot has it.
    if (seed := HOME / "seed.iso").exists():
        drive = f"file={seed},format=raw,media=cdrom,readonly=on"
        devices += ["-drive", drive]
    run(
        *("qemu-system-x86_64", "-name", "zino-machine", "-accel", "kvm"),
        *("-cpu", "host", "-smp", CPUS, "-m", "8192", "-display", "none"),
        *("-monitor", "none", "-serial", f"file:{HOME / 'console'}"),
        *("-smbios", "type=1,serial=zino-machine", "-nic", network),
        *("-device", "virtio-scsi-pci,id=scsi", "-device", "ich9-ahci,id=ahci"),
        *devices,
        *("-daemonize", "-pidfile", HOME / "pid"),
    )
    deadline = time.monotonic() + 180
    while subprocess.run(ssh_command("true"), check=False).returncode:
        if time.monotonic() > deadline:
            sys.exit(f"The machine does not answer; see {HOME / 'console'}.")
        time.sleep(2)


def stop():
    if not (pid := process()):
        return
    # The connection may end before the command does.
    subprocess.run(ssh_command("sudo systemctl poweroff"), check=False)
    deadline = time.monotonic() + 120
    while process():
        if time.monotonic() > deadline:
            print("It did not shut down, so it is switched off.", file=sys.stderr)
            os.kill(pid, signal.SIGKILL)
        time.sleep(1)


def snapshot(action):
    for disk in sorted(DISKS.glob("*.qcow2")):
        run("qemu-img", "snapshot", action, SNAPSHOT, disk)


def send_source():
    """The working tree with changes that are not committed, but without ignored files."""
    command = ("git", "ls-files", "-z", "--cached", "--others", "--exclude-standard")
    names = subprocess.check_output(command, cwd=REPO, text=True).split("\0")
    names = "\0".join(name for name in names if name and (REPO / name).is_file())
    with tempfile.TemporaryFile() as archive:
        # The times stay, so that cargo builds only what changed.
        pack = ("tar", "--create", "--null", "--files-from=-")
        subprocess.run(pack, cwd=REPO, input=names.encode(), stdout=archive, check=True)
        archive.seek(0)
        guest("rm -rf next && mkdir next && tar -C next -x", stdin=archive)


def install():
    print("Building and installing the working tree…", file=sys.stderr)
    send_source()
    guest("python3 -I next/tests/vm/machine/install.py")


def create():
    print("Creating the machine. This happens once…", file=sys.stderr)
    with cache_lock():
        image = prepared_image("debian", rebuild=False)
    # Left over from an attempt that failed.
    stop()
    shutil.rmtree(HOME, ignore_errors=True)
    DISKS.mkdir(parents=True, mode=0o700)
    run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "zino-machine", "-f", KEY)
    run("qemu-img", "convert", "-O", "qcow2", image, DISKS / "system.qcow2")
    run("qemu-img", "resize", "-q", DISKS / "system.qcow2", "24G")
    for name in POOL_DISKS:
        run("qemu-img", "create", "-q", "-f", "qcow2", DISKS / f"{name}.qcow2", "1G")
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        config = {"ssh_authorized_keys": [KEY.with_suffix(".pub").read_text().strip()]}
        (work / "user-data").write_text(f"#cloud-config\n{json.dumps(config)}\n")
        (work / "meta-data").write_text(
            "instance-id: zino-machine\nlocal-hostname: zino-machine\n"
        )
        options = ("-quiet", "-V", "cidata", "-J", "-r", "-o", HOME / "seed.iso")
        run("xorriso", "-as", "mkisofs", *options, "user-data", "meta-data", cwd=work)
    start()
    send_source()
    print("Making pools and a year of snapshots…", file=sys.stderr)
    guest("sudo python3 -I next/tests/vm/machine/setup.py")
    install()
    guest("sudo python3 -I zino/tests/vm/machine/setup.py --grant")
    stop()
    (HOME / "seed.iso").unlink()
    snapshot("-c")
    # Written last: without it the machine is not complete.
    (HOME / "ready").touch()


def up():
    if not (HOME / "ready").exists():
        create()
        start()
    else:
        start()
        install()
    show()


def reset():
    if not (HOME / "ready").exists():
        sys.exit("There is no complete machine. `up` creates one.")
    stop()
    snapshot("-a")
    up()


def show():
    if not process():
        print("The machine does not run.")
        return
    print(f"Zino: http://127.0.0.1:{WEB_PORT}, sign in as admin/admin or user/user")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    actions = {
        "up": (up, "start it and install the working tree"),
        "reset": (reset, "throw away every change, then the same as up"),
        "stop": (stop, "shut it down"),
        "status": (show, "say whether and where it runs"),
        "ssh": (None, "open a shell or run a command"),
    }
    commands = parser.add_subparsers(dest="action", metavar="ACTION")
    for name, (_, text) in actions.items():
        command = commands.add_parser(name, help=text, description=text)
        if name == "ssh":
            command.add_argument("command", nargs=argparse.REMAINDER)
    arguments = parser.parse_args()
    if os.geteuid() == 0:
        sys.exit("Run as a regular user.")
    if arguments.action == "ssh":
        command = ssh_command(*arguments.command)
        os.execvp(command[0], command)
    action, _ = actions[arguments.action or "up"]
    try:
        action()
    except subprocess.CalledProcessError as error:
        sys.exit(f"{Path(error.cmd[0]).name} failed with exit code {error.returncode}.")


if __name__ == "__main__":
    main()
