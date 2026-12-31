#!/usr/bin/env python3
"""Run scenarios in disposable Debian, Ubuntu or Proxmox guests and print their checked reports.

One scenario prints its report. Several, or `e2e` for all browser scenarios, run side by
side and print one object with a report per scenario. Host disks are never attached, and
only browser scenarios forward a loopback port.
"""

import argparse
import fcntl
import hashlib
import json
import os
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

from checks import (
    CheckFailed,
    datasets,
    e2e,
    helper,
    inventory,
    lifecycle,
    metrics,
    pam,
    parameters,
    schedules,
    shares,
    tasks,
    upgrade,
)


class System:
    def __init__(self, label, image, algorithm, digest):
        self.label = label
        self.image = image
        self.algorithm = algorithm
        self.digest = digest


BUILD = "20261217-2695"
DEBIAN = (
    f"https://cloud.debian.org/images/cloud/trixie/{BUILD}/debian-13-generic-amd64-{BUILD}.qcow2",
    "sha512",
    "9f1a8c1fbca490070086a4c815400a9e6da6815aabe14cc855f295177feb51b4"
    "d24eb88beeafcd8979231f7b0571b03cea264aa4a1c4eb8e18fcbcf8fb953c96",
)
UBUNTU = (
    "https://cloud-images.ubuntu.com/releases/26.04/release-20261212/ubuntu-26.04-server-cloudimg-amd64.img",
    "sha256",
    "3deac6366b7ab3a2f0c60e96292362ec707ea245c8a5d3cbdff02f5afaa6f1c0",
)
# prepare-image.sh turns the Debian image into pve and pbs: kernel and OpenZFS of Proxmox, not its
# installer. Only pbs also has the server itself.
SYSTEMS = {
    "debian": System("debian-13", *DEBIAN),
    "ubuntu": System("ubuntu-26.04", *UBUNTU),
    "pve": System("pve-9", *DEBIAN),
    "pbs": System("pbs-4", *DEBIAN),
}
TIME_LIMIT = 30 * 60
MIRRORS = ("mirror1", "mirror2")
# QEMU gives only these two SMART values.
SMART = {"ata": "ide-hd", "nvme": "nvme"}
SLOW = ",discard=unmap,throttling.bps-read={}"


class Scenario:
    def __init__(
        self,
        guest,
        check,
        *,
        mirrors=True,
        built=False,
        browser=False,
        disk="",
        smart=False,
    ):
        self.guest = guest
        self.check = check
        self.mirrors = mirrors
        self.built = built
        self.browser = browser
        self.disk = disk
        self.smart = smart


def browser(name):
    """Zino against tests/e2e/NAME.spec.js, with slow reads so that a scrub lasts."""
    check = e2e.checker(name)
    disk = SLOW.format(2 << 20)
    return Scenario(
        "guest/main.py",
        check,
        built=True,
        browser=True,
        disk=disk,
        smart=name in ("maintenance", "self-tests"),
    )


SCENARIOS = {
    "zfs": Scenario("zfs-guest.sh", inventory.check_report),
    "pam": Scenario("pam-guest.sh", pam.check_report, mirrors=False, built=True),
    # Slow reads keep scrubs and resilvers observable; discard enables TRIM.
    "tasks": Scenario("tasks-guest.sh", tasks.check_report, disk=SLOW.format(8 << 20)),
    "metrics": Scenario("metrics-guest.sh", metrics.check_report),
    "helper": Scenario(
        "helper-guest.sh", helper.check_report, disk=SLOW.format(8 << 20)
    ),
    "datasets": Scenario("datasets-guest.sh", datasets.check_report),
    "lifecycle": Scenario("lifecycle-guest.sh", lifecycle.check_report, mirrors=False),
    "parameters": Scenario(
        "parameters-guest.sh", parameters.check_report, mirrors=False
    ),
    "schedules": Scenario("schedules-guest.sh", schedules.check_report, mirrors=False),
    "upgrade": Scenario("upgrade-guest.sh", upgrade.check_report),
    "shares": Scenario("shares-guest.sh", shares.check_report, mirrors=False),
    **{f"e2e-{name}": browser(name) for name in e2e.EXPECTED},
}
GROUPS = {
    "e2e": [name for name in SCENARIOS if name.startswith("e2e-")],
    "all": list(SCENARIOS),
}
# Each guest gets four CPUs and 4 GiB.
JOBS = 3
# For several branches on each system; one takes about half a gigabyte.
KEPT_BUILDS = 40


class LabError(Exception):
    pass


def log(message):
    print(message, file=sys.stderr, flush=True)


def run(*argv, **options):
    subprocess.run([str(arg) for arg in argv], check=True, stdout=sys.stderr, **options)


def tail(path, count=25):
    lines = path.read_text(errors="replace").splitlines() if path.exists() else []
    return "\n".join(lines[-count:])


def cloud_image(system):
    """The pinned cloud image, kept in the Nix store after the first download."""
    source = SYSTEMS[system]
    options = ("--type", source.algorithm, "--print-path")
    command = ("nix-prefetch-url", *options, source.image, source.digest)
    path = Path(subprocess.check_output(command, text=True).splitlines()[-1])
    if path.parent != Path("/nix/store") or not path.is_file():
        raise LabError(f"Unexpected image path {path}")
    return path


def run_guest(command, work):
    """Boot a guest that needs nothing from the host and wait until it has stopped."""
    with guest(command, work) as process:
        await_poweroff(process, time.monotonic() + TIME_LIMIT)


def await_poweroff(process, deadline):
    try:
        process.wait(max(1, deadline - time.monotonic()))
    except subprocess.TimeoutExpired:
        log("The guest hit its time limit.")


def read_report(work):
    report = work / "report.json"
    text = report.read_text() if report.exists() else ""
    if not text:
        raise LabError(f"{tail(work / 'progress')}\nGuest returned no report.")
    return text


def cache_directory():
    """.cache in the main checkout, which all its worktrees share."""
    command = ("git", "rev-parse", "--path-format=absolute", "--git-common-dir")
    common = subprocess.check_output(command, cwd=REPO, text=True).strip()
    cache = Path(common).parent / ".cache"
    cache.mkdir(exist_ok=True)
    return cache


@contextmanager
def cache_lock(name="lock", mode=fcntl.LOCK_EX):
    """A second run waits for the first to make the same image instead of making its own."""
    with (cache_directory() / name).open("w") as lock:
        fcntl.flock(lock, mode)
        yield


def make_image(target, base, script, system, *, flat, source=False):
    """Boot BASE once with SCRIPT and keep the disk, but only if the script succeeded."""
    with tempfile.TemporaryDirectory(prefix="build.", dir=target.parent) as directory:
        work = Path(directory)
        step = Scenario(script, None, mirrors=False)
        make_seed(work, step, system, ["src.tar"] if source else [], source)
        run_guest(qemu_command(work, base, step), work)
        report = json.loads(read_report(work))
        log(json.dumps(report, indent=2))
        disk = work / "system.qcow2"
        if flat:
            run("qemu-img", "convert", "-O", "qcow2", disk, work / "flat.qcow2")
            disk = work / "flat.qcow2"
        disk.chmod(0o444)
        disk.replace(target)


def prepared_image(system, rebuild):
    """The system with every package installed.

    The name covers the cloud image and the script, so changing either builds a new one.
    It is flat, so that collecting garbage in the Nix store cannot break it.
    """
    script = HERE / "prepare-image.sh"
    source = SYSTEMS[system]
    content = f"{system}{source.digest}".encode() + script.read_bytes()
    key = hashlib.sha256(content).hexdigest()[:16]
    image = cache_directory() / f"{source.label}-{key}.qcow2"
    if rebuild or not image.exists():
        log(f"Preparing {image}. This happens once…")
        make_image(image, cloud_image(system), script.name, system, flat=True)
        # A layer built on the old contents would read garbage.
        for stale in image.parent.glob(f"zino-{key}-*.qcow2"):
            stale.unlink()
    return image


def source_files():
    """What the build needs, so that a changed test or document does not rebuild it."""
    command = (
        "git",
        "-C",
        str(REPO),
        "ls-files",
        "-z",
        "Cargo.toml",
        "Cargo.lock",
        "crates",
    )
    return sorted(filter(None, subprocess.check_output(command, text=True).split("\0")))


def built_image(system, base):
    """The prepared image with Zino built from the working tree, as a thin layer."""
    digest = hashlib.sha256((HERE / "build-zino.sh").read_bytes())
    for name in source_files():
        digest.update(
            f"{name}\0".encode() + hashlib.sha256((REPO / name).read_bytes()).digest()
        )
    prefix = f"zino-{base.stem.rsplit('-', 1)[1]}"
    image = base.parent / f"{prefix}-{digest.hexdigest()[:16]}.qcow2"
    with cache_lock(f"lock-{image.stem}"):
        if image.exists():
            os.utime(image)
            return image
        log("Building Zino in a guest…")
        make_image(image, base, "build-zino.sh", system, flat=False, source=True)
    return image


def forget_old_builds():
    builds = cache_directory().glob("zino-*.qcow2")
    builds = sorted(builds, key=lambda path: path.stat().st_mtime)
    for old in builds[:-KEPT_BUILDS]:
        old.unlink()
        (old.parent / f"lock-{old.stem}").unlink(missing_ok=True)


def pack_source(work):
    """Ship the crates and their vendored dependencies so the guest builds offline."""
    source = work / "src"
    (source / ".cargo").mkdir(parents=True)
    for name in source_files():
        target = source / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(REPO / name, target)
    config = subprocess.check_output(
        ("cargo", "vendor", "--locked", "vendor"),
        cwd=source,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    if "vendored-sources" not in config:
        raise LabError("cargo vendor printed no source replacement")
    (source / ".cargo/config.toml").write_text(config)
    with tarfile.open(work / "src.tar", "w") as archive:
        archive.add(source, arcname=".")


def free_port():
    """A free loopback port, so that several browser runs can share the host."""
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def make_seed(work, scenario, system, files, source=False):
    """The disk cloud-init reads: the guest script and the files it needs."""
    shutil.copy(HERE / scenario.guest, work / "user-data")
    (work / "meta-data").write_text("instance-id: zino-lab\nlocal-hostname: zino-lab\n")
    # Vendor data, because user data is the script itself. JSON is valid YAML.
    library = {"path": "/run/zino-lab.sh", "content": (HERE / "lab.sh").read_text()}
    kind = {"path": "/run/zino-system", "content": f"{system}\n"}
    config = json.dumps({"write_files": [library, kind]})
    (work / "vendor-data").write_text(f"#cloud-config\n{config}\n")
    if source:
        pack_source(work)
    options = ("-quiet", "-V", "cidata", "-J", "-r", "-o", "seed.iso")
    run(
        "xorriso",
        "-as",
        "mkisofs",
        *options,
        "user-data",
        "meta-data",
        "vendor-data",
        *files,
        cwd=work,
    )


def browser_files(work, name):
    """Guest code, throwaway secrets shared with Playwright, and the forwarded port."""
    # main.py is the user data.
    paths = [path for path in (HERE / "guest").glob("*.py") if path.name != "main.py"]
    units = ("zino.socket", "zino.service", "zino.zino-helper.service", "zino.sysusers")
    paths += [REPO / "debian" / unit for unit in units]
    for path in paths:
        shutil.copy(path, work)
    contents = {
        "scenario": name.removeprefix("e2e-"),
        "password": secrets.token_hex(18),
        "key-input": "".join(f"{secrets.token_hex(18)}\n" for _ in range(2)),
        # Zino must listen on the forwarded port, because it checks the Host header.
        "port": str(free_port()),
    }
    for file, text in contents.items():
        (work / file).write_text(text)
    return [*(path.name for path in paths), *contents]


def drive(name, file, extra=""):
    return ("-drive", f"file={file},format=qcow2,if=none,id={name}{extra}")


def serial_port(name, chardev):
    """A virtio port the guest sees as org.zino.NAME."""
    port = f"virtserialport,chardev={name},name=org.zino.{name}"
    return ("-chardev", chardev, "-device", port)


def qemu_command(work, base, scenario):
    """No host mounts or caller-supplied drive paths. Only a browser needs host loopback."""
    network = "user,model=virtio-net-pci"
    create = ("qemu-img", "create", "-q", "-f", "qcow2")
    run(*create, "-F", "qcow2", "-b", base, "system.qcow2", "12G", cwd=work)
    disks = ("pool", *(MIRRORS if scenario.mirrors else ()))
    devices = []
    for disk, model in SMART.items() if scenario.smart else ():
        run(*create, f"{disk}.qcow2", "1G", cwd=work)
        device = f"{model},drive={disk},serial=zino-{disk}"
        devices += [*drive(disk, f"{disk}.qcow2"), "-device", device]
    for disk in disks:
        run(*create, f"{disk}.qcow2", "1G", cwd=work)
        device = f"virtio-blk-pci,drive={disk},serial=zino-{disk}"
        devices += [*drive(disk, f"{disk}.qcow2", scenario.disk), "-device", device]
    if scenario.browser:
        port = (work / "port").read_text()
        network += f",hostfwd=tcp:127.0.0.1:{port}-:18081"
        # Playwright names harness steps on control.in; the guest answers on control.out.
        for direction in ("in", "out"):
            os.mkfifo(work / f"control.{direction}")
        devices += serial_port("ready", "file,id=ready,path=ready.json")
        devices += serial_port("control", "pipe,id=control,path=control")
    return [
        *(
            "qemu-system-x86_64",
            "-accel",
            "kvm",
            "-cpu",
            "host",
            "-smp",
            "4",
            "-m",
            "4096",
        ),
        *("-display", "none", "-monitor", "none", "-no-reboot"),
        *("-smbios", "type=1,serial=zino-lab", "-nic", network),
        *drive("system", "system.qcow2"),
        *("-device", "virtio-blk-pci,drive=system,bootindex=1"),
        *("-drive", "file=seed.iso,format=raw,media=cdrom,readonly=on"),
        *("-serial", "file:console", "-device", "virtio-serial-pci"),
        *serial_port("progress", "file,id=progress,path=progress"),
        *serial_port("report", "file,id=report,path=report.json"),
        *devices,
    ]


RUNNING = set()


def stop_everything(*_):
    """Worker threads wait for these, so end them before leaving."""
    for process in list(RUNNING):
        process.terminate()
    sys.exit("Stopped.")


@contextmanager
def guest(command, work):
    """Boot the guest and make sure it is gone afterwards."""
    process = subprocess.Popen(command, cwd=work, stdout=sys.stderr)
    RUNNING.add(process)
    try:
        yield process
    finally:
        RUNNING.discard(process)
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def wait_for_ready(process, work, deadline):
    ready = work / "ready.json"
    while True:
        try:
            json.loads(ready.read_text())
            return
        except (FileNotFoundError, ValueError):
            pass
        if process.poll() is not None or time.monotonic() > deadline:
            raise LabError(
                f"{tail(work / 'progress')}\nGuest stopped before Zino was ready."
            )
        time.sleep(1)


def contains_key_material(work, text):
    keys = (work / "key-input").read_text().split()
    # The helper socket carries a passphrase as hex.
    return any(key in text or key.encode().hex() in text for key in keys)


def run_browser(work, name, system):
    """Run Playwright against the guest and tell the guest when it has finished."""
    log(f"{name}: Zino is running in the guest; starting Playwright…")
    # Hold the control FIFO open so QEMU never sees EOF before we answer.
    control = os.open(work / "control.in", os.O_RDWR)
    environment = os.environ | {
        "ZINO_URL": f"http://127.0.0.1:{(work / 'port').read_text()}",
        "ZINO_SCENARIO": name.removeprefix("e2e-"),
        "ZINO_SYSTEM": system,
        "ZINO_USER": "alice",
        "ZINO_PASSWORD": (work / "password").read_text(),
        "ZINO_REFERENCE": str(work / "ready.json"),
        "ZINO_OUTPUT": str(work / "playwright"),
        "ZINO_CONTROL": str(work / "control"),
        "ZINO_KEY_INPUT": str(work / "key-input"),
    }
    config = REPO / "tests/e2e/playwright.config.js"
    command = ("playwright", "test", "--config", str(config))
    browser = subprocess.Popen(
        command, env=environment, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
    )
    RUNNING.add(browser)
    try:
        text = browser.communicate()[0].decode(errors="replace")
    finally:
        RUNNING.discard(browser)
        os.write(control, b"done\n")
    if contains_key_material(work, text):
        return "Found key material in the browser log; withholding output."
    log(f"{name}:\n{text}")
    return (
        f"Playwright failed with exit code {browser.returncode}."
        if browser.returncode
        else None
    )


def capture(name, system, image):
    """Run one scenario and return its report and the problem it had, if any."""
    scenario = SCENARIOS[name]
    with tempfile.TemporaryDirectory(prefix="zino-lab.", dir="/tmp") as directory:
        work = Path(directory)
        files = browser_files(work, name) if scenario.browser else []
        make_seed(work, scenario, system, files)
        command = qemu_command(work, image, scenario)
        log(f"{name}: booting {SYSTEMS[system].label}…")
        started = time.monotonic()
        deadline = started + TIME_LIMIT
        problem = None
        with guest(command, work) as process:
            if scenario.browser:
                wait_for_ready(process, work, deadline)
                problem = run_browser(work, name, system)
            await_poweroff(process, deadline)
        text = read_report(work)
        if scenario.browser and contains_key_material(work, text):
            raise LabError(
                "Found key material in the guest report; withholding output."
            )
    report = json.loads(text)
    try:
        scenario.check(report)
    except CheckFailed as error:
        problem = f"{problem}\n{error}" if problem else str(error)
    log(
        f"{name}: {'failed' if problem else 'passed'} after {time.monotonic() - started:.0f} s"
    )
    return report, problem


def attempt(name, system, image):
    try:
        return capture(name, system, image)
    # The last two come from a report that ends early. The other guests go on.
    except (
        LabError,
        OSError,
        subprocess.CalledProcessError,
        ValueError,
        LookupError,
    ) as error:
        log(f"{name}: failed")
        return None, f"{type(error).__name__}: {error}"


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    choices = [*SCENARIOS, *GROUPS]
    parser.add_argument(
        "scenario",
        nargs="+",
        choices=choices,
        metavar="SCENARIO",
        help=", ".join(choices),
    )
    parser.add_argument(
        "--system",
        choices=SYSTEMS,
        default="debian",
        help="what the guests run (default %(default)s)",
    )
    parser.add_argument(
        "--jobs", type=int, default=JOBS, help="guests at once (default %(default)s)"
    )
    parser.add_argument(
        "--rebuild-image", action="store_true", help="prepare the guest image again"
    )
    arguments = parser.parse_args()
    system = arguments.system
    names = list(
        dict.fromkeys(n for s in arguments.scenario for n in GROUPS.get(s, [s]))
    )
    if os.geteuid() == 0:
        sys.exit("Run as a regular user.")
    # Let the cleanup run when the lab is stopped from outside.
    signal.signal(signal.SIGTERM, stop_everything)
    try:
        e2e.check_names()
        with cache_lock():
            forget_old_builds()
            prepared = prepared_image(system, arguments.rebuild_image)
        needs_build = any(SCENARIOS[name].built for name in names)
        # Different builds run side by side, but not while something is prepared or removed.
        with cache_lock(mode=fcntl.LOCK_SH):
            built = built_image(system, prepared) if needs_build else None
    except (CheckFailed, LabError) as error:
        sys.exit(str(error))
    images = [built if SCENARIOS[name].built else prepared for name in names]
    with ThreadPoolExecutor(arguments.jobs) as pool:
        systems = [system] * len(names)
        done = pool.map(attempt, names, systems, images)
        results = dict(zip(names, done, strict=True))
    reports = {name: report for name, (report, _) in results.items()}
    output = reports[names[0]] if len(names) == 1 else reports
    print(json.dumps(output, indent=2, ensure_ascii=False))
    problems = [
        f"{name}: {problem}" for name, (_, problem) in results.items() if problem
    ]
    if problems:
        sys.exit("\n\n".join(["Review the report before using it.", *problems]))


if __name__ == "__main__":
    main()
