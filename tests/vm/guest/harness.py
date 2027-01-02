"""What every browser scenario in the guest shares: accounts, storage, Zino and the report."""

import hashlib
import json
import os
import pwd
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PORTS = "/dev/virtio-ports/org.zino."
SEED = Path("/root/seed")  # Out of reach for the test accounts.
TOOLS = Path("/usr/local/lib/zino-lab")
ZINO = "/usr/local/bin/zino"
MEDIA = Path("/mnt/media")
CLEAN = {"LC_ALL": "C", "PATH": "/usr/sbin:/usr/bin:/sbin:/bin"}
GRANT = "--datasets tank/media"
SHARES = f"{GRANT} --shares"
ACCOUNTS = f"{SHARES} --smb-users --accounts"
UPGRADES = "--pool-upgrade old --pool-upgrade half --pool-upgrade boot"
POOLS = "zpool list -jp -o name,guid,health,size,allocated,free"


def words(command):
    """Split a fixed command line of the harness; nothing here goes through a shell."""
    return shlex.split(command) if isinstance(command, str) else command


def run(command, **options):
    """Run a harness command; a failure ends the whole run."""
    subprocess.run(words(command), check=True, **options)


def output(command, check=True, stderr=None):
    """Standard output of a harness command."""
    result = subprocess.run(
        words(command), check=check, stdout=subprocess.PIPE, stderr=stderr
    )
    return result.stdout.decode(errors="replace")


def as_user(user, command):
    return words(f"setpriv --reuid={user} --regid={user} --init-groups {command}")


def wait_until(what, condition, tries=50, delay=0.1):
    for _ in range(tries):
        if condition():
            return
        time.sleep(delay)
    raise RuntimeError(f"timed out waiting for {what}")


def exit_code(process):
    code = process.wait()
    return code if code >= 0 else 128 - code


def terminate(process):
    process.send_signal(signal.SIGTERM)
    return exit_code(process)


def spawn_in(directory):
    """Keep a filesystem busy until the process is killed."""
    return subprocess.Popen(["sleep", "600"], cwd=directory)


def manifest(directory):
    """Everything a copy of the files must keep."""
    shared = {}
    entries = {}
    for path in sorted(directory.rglob("*")):
        facts = path.lstat()
        name = str(path.relative_to(directory))
        shared.setdefault(facts.st_ino, []).append(name)
        attributes = {
            key: os.getxattr(path, key, follow_symlinks=False).hex()
            for key in os.listxattr(path, follow_symlinks=False)
        }
        content = None
        if path.is_symlink():
            content = str(path.readlink())
        elif path.is_file():
            content = hashlib.sha256(path.read_bytes()).hexdigest()
        entries[name] = (
            facts.st_mode,
            facts.st_uid,
            facts.st_gid,
            facts.st_size,
            facts.st_mtime_ns,
            attributes,
            content,
        )
    links = sorted(names for names in shared.values() if len(names) > 1)
    return entries, links


def trace(pid, options, log):
    """Attach strace as root and wait until it is in place."""
    tracer = subprocess.Popen(words(f"strace -f -qq {options} -o {log} -p {pid}"))
    status = Path(f"/proc/{pid}/status")
    attached = re.compile(rf"^TracerPid:\s*{tracer.pid}$", re.MULTILINE)
    wait_until("strace", lambda: attached.search(status.read_text()))
    return tracer


def send(port, text):
    with Path(PORTS + port).open("wb", buffering=0) as file:
        write_all(file.fileno(), text.encode())


def write_all(fd, data):
    view = memoryview(data)
    while view:
        view = view[os.write(fd, view) :]


# --- preparation ---


def prepare_storage():
    # Ubuntu and Proxmox VE load the module at boot, so set the parameters while it runs.
    run("modprobe zfs")
    parameters = Path("/sys/module/zfs/parameters")
    # Keep little scrub I/O in flight so pause does not drain the test pool.
    (parameters / "zfs_scan_vdev_limit").write_text("1048576\n")
    (parameters / "zfs_vdev_scrub_max_active").write_text("1\n")
    # ZED skips its start condition while the module is not loaded at boot.
    run("systemctl restart zfs-zed.service")
    run("udevadm settle")
    # Slow small discards so an unthrottled TRIM lasts through browser actions.
    sectors = output("blockdev --getsz /dev/vdb").strip()
    run(
        f"dmsetup create zino-tank --table '0 {sectors} delay /dev/vdb 0 0 /dev/vdb 0 10'"
    )
    (parameters / "zfs_trim_extent_bytes_max").write_text("131072\n")
    (parameters / "zfs_trim_queue_limit").write_text("1\n")
    run("zpool create -m none tank /dev/mapper/zino-tank")
    run("zpool sync tank")


def prepare_media():
    """The granted subtree with a local override and a limit, and one child."""
    run("zfs set compression=lz4 tank")
    run(
        f"zfs create -o mountpoint={MEDIA} -o quota=128M -o compression=zstd tank/media"
    )
    run("zfs create tank/media/photos")


def prepare_accounts():
    # alice may start the write helper and nothing else as root; bob is a bystander.
    for user in ("alice", "bob"):
        run(f"useradd --create-home --shell /bin/bash {user}")
    password = (SEED / "password").read_text().strip()
    run("chpasswd", input=f"alice:{password}\n".encode())
    helper = f"{ZINO} helper"
    rule = Path("/etc/sudoers.d/zino-helper")
    rule.write_text(
        f"alice ALL=(root) NOPASSWD: {helper}, {helper} --read-only, {helper} {GRANT}, {helper} {SHARES}, {helper} {ACCOUNTS}, {helper} {UPGRADES}\n"
    )
    rule.chmod(0o440)
    run("visudo -cq")
    # The test accounts run this one but cannot read the seed.
    TOOLS.mkdir(parents=True)
    shutil.copy(SEED / "peer.py", TOOLS)


def start_scrub():
    """Start a scrub over SSH with a guest-only key that allows one fixed command."""
    directory = Path(tempfile.mkdtemp(prefix="scrub.", dir="/run"))
    key = directory / "key"
    run(f"ssh-keygen -q -t ed25519 -N '' -f {key}")
    public = key.with_suffix(".pub").read_text().strip()
    host = Path("/etc/ssh/ssh_host_ed25519_key.pub").read_text().strip()
    (directory / "authorized_keys").write_text(
        f'restrict,command="/usr/sbin/zpool scrub tank" {public}\n'
    )
    (directory / "known_hosts").write_text(f"[127.0.0.1]:2222 {host}\n")
    run(
        "/usr/sbin/sshd -f /dev/null -p 2222 -o ListenAddress=127.0.0.1 -o UsePAM=yes "
        "-o AuthenticationMethods=publickey -o PermitRootLogin=forced-commands-only "
        f"-o AuthorizedKeysFile={directory}/authorized_keys -o PidFile={directory}/pid"
    )
    run(
        "ssh -F /dev/null -p 2222 -o BatchMode=yes -o StrictHostKeyChecking=yes "
        f"-o UserKnownHostsFile={directory}/known_hosts -i {key} root@127.0.0.1 scrub"
    )
    os.kill(int((directory / "pid").read_text()), signal.SIGTERM)
    shutil.rmtree(directory)


# --- independent readings ---


def document(command, optional=False):
    """A native JSON answer, or None for a blank one."""
    text = output(command, check=not optional, stderr=subprocess.DEVNULL)
    return json.loads(text) if text.strip() else None


def restored_file():
    docs = MEDIA / "docs"
    copy = docs / "remove-me.restored"
    if not copy.is_file():
        return {}

    def facts(path):
        return output(f"stat -c %u:%g:%a:%y {path}").strip()

    return {
        "copy": copy.read_text(),
        "race": (docs / "race").read_text(),
        "dated": [path.name for path in docs.glob("remove-me (*)")],
        "copy_stat": facts(copy),
        "shared": [
            facts(docs / name).split(":")[2] for name in ("shared", "shared.restored")
        ],
        "snapshot_stat": facts(docs / ".zfs/snapshot/recovery/remove-me"),
    }


def reading(step, cli):
    """Root readings with Zino's own arguments, for an independent comparison."""
    every = "-jp -t filesystem,volume"
    columns = "name,guid,type,used,available,referenced,mounted,mountpoint,volsize"
    properties = "guid,compression,quota,encryption,keystatus,origin,encryptionroot,keyformat,keylocation"
    settable = (
        "guid,compression,atime,recordsize,sync,quota,reservation,volsize,volblocksize"
    )
    snapshots = "zfs list -jp -t snapshot -o name,guid,creation"
    sample = MEDIA / "docs/sample.txt"
    devices = sorted(Path("/sys/block").iterdir())
    return {
        "step": step,
        "list": document(POOLS),
        "status": document("zpool status -j"),
        "datasets": document(f"zfs list {every} -o {columns}"),
        "properties": document(f"zfs get {every} {properties}"),
        # An empty host may refuse these; the browser tests only read them with pools.
        "snapshots": document(snapshots, optional=True),
        "settable": document(f"zfs get {every} {settable}", optional=True),
        "tasks": document("zpool status -jpt"),
        "cli": cli,
        "diskstats": Path("/proc/diskstats").read_text(),
        # Virtual devices have no `device` link.
        "block": "".join(
            f"{d.name} {(d / 'removable').read_text().strip()} {int((d / 'device').exists())}\n"
            for d in devices
        ),
        "rollback": sample.read_text() if sample.is_file() else "",
        "restored": restored_file(),
    }


# --- what Zino may change ---


class Drift:
    """Only Zino runs between two harness steps, so nothing else may change then.

    With the helper, Zino may scrub and trim tank, scrub the errors of worn and
    change datasets under tank/media, and nothing else. The host compares the exact commands.
    """

    WRITE = re.compile(
        r"> [0-9.:-]+ (zpool (scrub|trim)( -[psc])? -- tank|zpool scrub -e -- worn"
        r"|zpool upgrade old|zpool set feature@head_errlog=enabled half"
        r"|zfs (snapshot|set|inherit( -r)?|create( .*)?|clone|rename|destroy( -r)?|rollback( -r)?"
        r"|change-key .*|load-key( -L file:///proc/[0-9]+/fd/[0-9]+)?|unload-key) -- .*)"
    )
    PROPERTY = re.compile(
        r"[<>] tank/media(/[^\t]+)?\t"
        r"(compression|atime|recordsize|sync|quota|reservation|volsize|refreservation"
        r"|acltype|canmount|mountpoint|setuid|devices)\t.*"
        r"|> tank/media/private\tkeylocation\t.*"
        r"|[<>] tank\torg.debian:periodic-(scrub|trim)\t.*"
    )
    FEATURE = re.compile(
        r"< tank\tfeature@(livelist|encryption|large_blocks|physical_rewrite)\tenabled\tlocal"
        r"|> tank\tfeature@(livelist|encryption|large_blocks|physical_rewrite)\tactive\tlocal"
    )
    # `zilsaxattr` follows the intent log, not a command. The scenario `upgrade` compares the
    # features of its pools itself.
    ACCOUNTING = re.compile(
        r"\s(allocated|free|capacity|fragmentation|freeing|leaked|load_guid|expandsize"
        r"|feature@zilsaxattr)\s"
        r"|^(old|half)\tfeature@"
    )
    WATCHED = "/etc /home/alice /usr/local"
    MARKER = Path("/run/marker")

    def __init__(self, writes_allowed, own_files=()):
        self.writes_allowed = writes_allowed
        # What the helper may replace below the watched directories.
        self.own_files = own_files
        self.writes, self.properties, self.features = [], [], []
        self.unexpected, self.changed_files = [], []
        self.snapshot()

    @classmethod
    def state(cls):
        """All pools, so export and creation by the harness stay comparable."""

        def answer(command):
            text = output(command, check=False, stderr=subprocess.STDOUT)
            return [line for line in text.split("\n") if line]

        columns = "-H -o name,property,value,source"
        pools = answer(f"zpool get {columns} all")
        return [
            *answer("zpool history"),
            *(line for line in pools if not cls.ACCOUNTING.search(line)),
            *answer(f"zfs get {columns} -s local,received all"),
        ]

    @classmethod
    def newer_files(cls, marker):
        return output(
            f"find {cls.WATCHED} -newer {marker} -printf '%TT %p\\n'"
        ).splitlines()

    def snapshot(self):
        self.expected = self.state()
        self.MARKER.touch()

    def verify(self):
        for line in differences(self.expected, self.state()):
            if self.writes_allowed and self.WRITE.fullmatch(line):
                self.writes.append(line)
            elif self.writes_allowed and self.PROPERTY.fullmatch(line):
                self.properties.append(line)
            elif self.writes_allowed and self.FEATURE.fullmatch(line):
                self.features.append(line)
            else:
                self.unexpected.append(line)
        newer = self.newer_files(self.MARKER)
        if changed := [f for f in newer if f.split(" ", 1)[1] not in self.own_files]:
            self.changed_files += changed
            # Name the unit that ran at that time; the guest is gone afterwards.
            self.changed_files += output(
                "journalctl -o short-iso -t systemd --since -5min --no-pager"
            ).splitlines()


def differences(before, after):
    """Changed lines in the order of diff(1), marked with < and >."""
    with tempfile.TemporaryDirectory() as directory:
        for name, lines in (("before", before), ("after", after)):
            (Path(directory) / name).write_text("".join(f"{line}\n" for line in lines))
        text = output(f"diff {directory}/before {directory}/after", check=False)
    return [line for line in text.split("\n") if line.startswith(("<", ">"))]


# --- Zino and its steps ---


class Lab:
    """A guest with Zino, driven step by step from the browser.

    A scenario prepares storage, starts what it needs and adds one method per harness
    step, named step_NAME. Anything else the host sends ends the run.
    """

    SERVE = ""
    # The account that runs `serve`.
    USER = "alice"
    # Zino may change storage from the start. Exact changes are compared on the host.
    WRITES = True
    OWN_FILES = ()
    SERVER_LOG = Path("/run/zino.log")
    HELPER_LOG = Path("/run/helper.log")
    KEY_TRACE = Path("/run/key-exec")

    def __init__(self):
        self.port = (SEED / "port").read_text()
        self.helper = None
        self.cli = None
        self.steps, self.restarts, self.helper_exits = [], [], []
        self.HELPER_LOG.touch()

    def log_in(self):
        """Stand-in for a login, which brings the runtime directory."""
        run(f"install -d -m 700 -o alice -g alice {self.web.parent}")

    def prepare(self):
        """Storage the scenario expects, before Zino starts."""

    def start(self):
        self.start_server()

    def finish(self):
        """Stop what the scenario started besides the server."""
        if self.helper:
            self.stop_helper()

    def run(self):
        # The harness, not Zino, prepares storage and the operator account.
        prepare_storage()
        prepare_accounts()
        self.log_in()
        self.prepare()
        self.drift = Drift(self.WRITES, self.OWN_FILES)
        self.start()
        # Stand-in for an SSH tunnel: QEMU forwards host loopback to this port only.
        forwarder = subprocess.Popen(
            words(f"socat TCP-LISTEN:18081,reuseaddr,fork {self.entrance}")
        )
        # Independent reading as root for the browser comparison.
        send("ready", output(POOLS))
        print("READY: waiting for the host")
        self.answer_steps()

        terminate(forwarder)
        self.finish()
        running = self.server.poll() is None
        code = terminate(self.server) if running else exit_code(self.server)
        self.finish_trace(self.tracer)
        self.drift.verify()
        send("report", json.dumps(self.report(running, code)))

    # setpriv execs Zino, so this process is the server itself and receives SIGTERM.
    # strace runs as root, attached from outside, to record Zino's network calls.
    def start_server(self):
        command = as_user(self.USER, f"{ZINO} serve {self.SERVE}")
        with self.SERVER_LOG.open("ab") as log:
            self.server = subprocess.Popen(
                command, stdout=log, stderr=subprocess.STDOUT
            )
        wait_until(
            "the listener",
            lambda: str(self.web) in output("ss -lxH"),
            delay=0.2,
        )
        calls = "-s 0 -e trace=accept4,connect,sendto,sendmsg"
        self.tracer = trace(self.server.pid, calls, f"/run/strace.{self.server.pid}")

    def stop_server(self):
        self.restarts.append(terminate(self.server))
        self.finish_trace(self.tracer)

    @staticmethod
    def finish_trace(tracer):
        if exit_code(tracer) != 0:
            raise RuntimeError("strace failed")

    def trace_helper(self):
        """Record every command the helper runs, to look for key material later."""
        pid = int(output(f"pgrep -f '^{ZINO} helper {GRANT}$'"))
        calls = "-s 4096 -e trace=execve,execveat"
        self.key_tracer = trace(pid, calls, self.KEY_TRACE)

    @property
    def web(self):
        """Where a `serve` by hand listens."""
        return Path(f"/run/user/{pwd.getpwnam(self.USER).pw_uid}/zino.sock")

    @property
    def entrance(self):
        """What the forwarded port leads to, for socat. As root it may connect."""
        return f"UNIX-CONNECT:{self.web}"

    @property
    def socket(self):
        return Path(f"/run/zino/{pwd.getpwnam(self.USER).pw_uid}.sock")

    # alice starts the helper through a narrow sudo rule, as an operator would.
    def helper_command(self, options):
        return as_user("alice", f"sudo -n {ZINO} helper {options}")

    def start_helper(self, options=""):
        command = self.helper_command(options)
        with self.HELPER_LOG.open("ab") as log:
            self.helper = subprocess.Popen(
                command, stdout=log, stderr=subprocess.STDOUT
            )
        wait_until("the helper socket", self.socket.is_socket, delay=0.2)

    def stop_helper(self):
        self.helper_exits.append(terminate(self.helper))
        self.helper = None
        if self.socket.exists():
            raise RuntimeError("the helper left its socket behind")

    # Local commands as an SSH user would run them; root must be refused (ADR 0019).
    def local(self, name, user, command):
        command = words(command) if user == "root" else as_user(user, command)
        result = subprocess.run(
            command,
            env=CLEAN,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            check=False,
        )
        code = result.returncode if result.returncode >= 0 else 128 - result.returncode
        self.cli[name] = {
            "exit": code,
            "out": result.stdout.decode(errors="replace"),
            "err": result.stderr.decode(errors="replace"),
        }

    def local_commands(self, commands):
        """Storage state and the watched paths must be unchanged by the commands."""
        self.cli = {}
        marker = Path("/run/cli.before")
        before = Drift.state()
        marker.touch()
        commands()
        same = Drift.state() == before and not Drift.newer_files(marker)
        self.cli["unchanged"] = same

    def step_observe(self):
        """Only answer with a reading."""

    @classmethod
    def step_names(cls):
        prefix = "step_"
        names = (
            name
            for name in dir(cls)
            if name.startswith(prefix) and name != "step_names"
        )
        return {name.removeprefix(prefix).replace("_", "-"): name for name in names}

    # A new inventory reading needs the previous shared one to expire.
    SYNC = ("inventory", "change", "remove")
    EXPIRE = (
        *SYNC,
        "deny",
        "allow",
        "empty",
        "file-setup",
        "hold-load",
        "lock-native",
        "unmount-photos",
        "family",
        "unmount-family",
        "family-gone",
        "mount-photos",
        "stop-smbd",
        "edit",
        "late",
    )

    def answer_steps(self):
        known = self.step_names()
        control = os.open(PORTS + "control", os.O_RDWR)
        pending = b""
        while True:
            while b"\n" not in pending:
                data = os.read(control, 4096)
                if not data:
                    return
                pending += data
            line, pending = pending.split(b"\n", 1)
            step = line.decode()
            self.drift.verify()
            self.cli = None
            print(f"Harness step at {time.monotonic():.0f} s: {step}")
            if step not in known:
                return
            getattr(self, known[step])()
            self.steps.append(step)
            if step in self.SYNC:
                run("zpool sync")
            run("udevadm settle")
            self.drift.snapshot()
            if step in self.EXPIRE:
                time.sleep(2)
            write_all(control, json.dumps(reading(step, self.cli)).encode() + b"\n")

    # --- the report ---

    def secrets_in(self, name, *texts):
        plain = (SEED / name).read_text().split()
        # The helper socket carries a passphrase as hex.
        secrets = [*plain, *(secret.encode().hex() for secret in plain)]
        return any(secret in text for secret in secrets for text in texts)

    def logs(self):
        paths = (self.SERVER_LOG, self.HELPER_LOG)
        return [path.read_text(errors="replace") for path in paths]

    def check_secrets(self):
        """Never forward a report if a generated secret appears in the diagnostics."""
        server_log, helper_log = self.logs()
        if self.secrets_in("password", server_log, helper_log):
            sys.exit("Found guest credentials in a log; withholding report.")
        history = output("zpool history -il", check=False)
        lines = self.drift.writes + self.drift.unexpected
        journal = output("journalctl --no-pager")
        executed = (
            self.KEY_TRACE.read_text(errors="replace")
            if self.KEY_TRACE.exists()
            else ""
        )
        everything = (
            executed,
            history,
            journal,
            server_log,
            helper_log,
            "\n".join(lines),
        )
        if self.secrets_in("key-input", *everything):
            sys.exit("Found key material in guest diagnostics; withholding report.")

    def report(self, running, code):
        self.check_secrets()
        server_log, helper_log = self.logs()
        calls = []
        for path in Path("/run").glob("strace.*"):
            calls += path.read_text(errors="replace").splitlines()
        # Count IP destinations without exporting payloads or addresses.
        destination = re.compile(r"(connect|sendto|sendmsg)\(")
        outgoing = sum(1 for c in calls if destination.search(c) and "AF_INET" in c)
        drift = self.drift
        return {
            "rustc": output("rustc --version").strip(),
            "running_until_stop": running,
            "exit_after_sigterm": code,
            "restart_exits": self.restarts,
            "traced_calls": len(calls),
            "outgoing": outgoing,
            "allowed_writes": drift.writes,
            "helper_exits": self.helper_exits,
            "allowed_properties": drift.properties,
            "allowed_features": drift.features,
            "helper_log": helper_log,
            "storage_unchanged": not drift.unexpected,
            "drift": drift.unexpected,
            "steps": self.steps,
            "unused_steps": sorted(set(self.step_names()) - {"observe", *self.steps}),
            "changed_files": drift.changed_files,
            "password_logged": False,
            "key_logged": False,
            "server_log": server_log,
        }
