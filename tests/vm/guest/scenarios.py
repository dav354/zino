"""Browser scenarios. Each starts from a fresh guest and prepares its own storage.

The Playwright file with the same name drives the steps.
"""

import json
import os
import pwd
import re
import secrets
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

from harness import (
    ACCOUNTS,
    CLEAN,
    GRANT,
    MEDIA,
    POOLS,
    SEED,
    SHARES,
    TOOLS,
    UPGRADES,
    ZINO,
    Lab,
    as_user,
    document,
    exit_code,
    manifest,
    output,
    prepare_media,
    run,
    spawn_in,
    start_scrub,
    terminate,
    trace,
    wait_until,
    words,
)

SLOW = Path("/opt/slow")  # /run is noexec.
# Ask the network for Time Machine targets, as a Mac does.
TIME_MACHINES = """\
import socket
query = bytes([0, 1, 0, 0, 0, 1] + [0] * 6) + b"\\x06_adisk\\x04_tcp\\x05local\\0\\0\\x0c\\0\\1"
asker = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
asker.bind(("10.99.0.2", 0))
asker.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton("10.99.0.2"))
asker.settimeout(5)
asker.sendto(query, ("224.0.0.251", 5353))
try:
    print(asker.recv(9000))
except TimeoutError:
    print("nobody answers")
"""
# A snapshot waits before it runs, until the harness releases it.
HELD_SNAPSHOT = f"""\
if [[ ${{1-}} == snapshot ]]; then
    echo $$ >{SLOW}/started
    until [[ -e {SLOW}/release ]]; do sleep 0.1; done
    # Far more than a pipe holds. Without a reader it would end here.
    for n in {{1..20000}}; do echo "held snapshot $n"; done >&2 || exit
fi
"""
# The helper learns that a key was loaded only after the harness replaced the grant.
HELD_LOAD = f"""\
if [[ ${{1-}} == load-key ]]; then
    until [[ -e {SLOW}/load ]]; do sleep 0.1; done
    {SLOW}/zfs "$@" || exit
    touch {SLOW}/loaded
    until [[ -e {SLOW}/replaced ]]; do sleep 0.1; done
    exit
fi
"""


def wrap(program, script):
    """Run a script before every start of a native program, until it is unmounted."""
    program = Path(program)
    SLOW.mkdir(exist_ok=True)
    shutil.copy2(program, SLOW / program.name)
    wrapper = SLOW / f"wrapped-{program.name}"
    wrapper.write_text(f'#!/bin/bash\n{script}exec {SLOW / program.name} "$@"\n')
    wrapper.chmod(0o755)
    run(f"mount --bind {wrapper} {program}")


def wrap_zfs(script):
    wrap("/usr/sbin/zfs", script)


def wrap_reload():
    """Hold the next `systemctl daemon-reload` on request, and then do nothing."""
    shutil.copy2("/usr/bin/systemctl", SLOW / "systemctl")
    wrapper = SLOW / "reload"
    wrapper.write_text(f"""\
#!/bin/bash
if [[ "$*" == daemon-reload && -e {SLOW}/hold-reload ]]; then
    touch {SLOW}/started
    until [[ -e {SLOW}/release ]]; do sleep 0.1; done
    exit 1
fi
exec {SLOW}/systemctl "$@"
""")
    wrapper.chmod(0o755)
    run(f"mount --bind {wrapper} /usr/bin/systemctl")


def fill_pool():
    """Enough data that the throttled disk keeps a scrub running for minutes."""
    run("zfs create -o mountpoint=/mnt/fill tank/fill")
    with Path("/mnt/fill/data").open("wb") as file:
        file.writelines(os.urandom(1 << 20) for _ in range(512))
    run("zpool sync tank")


class Explorer(Lab):
    """Reading, sign-in, stale data and native work, with Zino in read-only mode."""

    SERVE = "--read-only"
    WRITES = False

    def step_inventory(self):
        run("zfs set compression=lz4 tank")
        run(f"zfs create -o mountpoint={MEDIA} -o quota=128M tank/media")
        run("zfs create -u tank/media/photos")
        run("zfs create -V 32M tank/volume")
        mirror = "mirror /dev/vdc /dev/vdd"
        run(f"zpool create -o compatibility=legacy -m none archive {mirror}")
        run("zpool offline -f archive /dev/vdd")

    def step_share(self):
        run("systemctl start nfs-server")
        run(f"exportfs -o ro,no_subtree_check 10.20.0.0/24:{MEDIA}")

    def step_unshare(self):
        run("systemctl stop nfs-server")

    def step_change(self):
        run("zfs set compression=zstd tank/media")
        run("zfs snapshot -- tank@root tank/media@external tank/volume@external")

    def step_remove(self):
        run("zfs destroy tank/media/photos")

    def step_deny(self):
        Path("/dev/zfs").chmod(0o600)

    def step_allow(self):
        Path("/dev/zfs").chmod(0o666)

    def step_scrub(self):
        fill_pool()
        start_scrub()

    def step_restart(self):
        self.stop_server()
        self.local_commands(self.status_commands)
        self.start_server()

    def status_commands(self):
        self.local("status", "alice", f"{ZINO} status")
        # Scrub progress changes allocation each sync, so read root right after.
        self.cli["root_list"] = document(POOLS)
        self.local("tasks", "alice", f"{ZINO} tasks")
        self.local("root", "root", f"{ZINO} status")

    def step_pause(self):
        run("zpool scrub -p tank")
        self.local_commands(self.follow_commands)

    def follow_commands(self):
        self.local("tasks", "alice", f"{ZINO} tasks")
        follow = f"timeout --preserve-status -s INT 6 {ZINO} tasks follow"
        self.local("follow", "alice", follow)

    def step_resume(self):
        run("zpool scrub tank")

    def step_journal(self):
        run("usermod -aG systemd-journal alice")
        self.stop_server()
        self.start_server()

    def step_unit(self):
        run("zpool scrub -s tank")
        run("systemctl start --no-block zfs-scrub@tank.service")
        time.sleep(2)

    def step_unit_ended(self):
        self.stop_server()
        unit = "zfs-scrub@archive.service"
        run(f"systemctl start {unit}")
        state = f"systemctl show -P ActiveState {unit}"
        wait_until(
            "the end of the scrub", lambda: output(state).strip() == "inactive", 300
        )
        self.start_server()

    def step_empty(self):
        run("systemctl stop zfs-scrub@tank.service")
        run("zpool export -a")


class Maintenance(Lab):
    """Scrub and TRIM through the helper, and who may talk to it."""

    def prepare(self):
        # The browser starts from an idle pool with one cancelled scrub.
        fill_pool()
        run("zpool scrub tank")
        run("zpool scrub -s tank")

    def step_helper(self):
        self.start_helper()

    def step_ssh_resume(self):
        start_scrub()

    def step_peer(self):
        self.local_commands(self.peer_commands)

    # Other accounts and root on alice's helper socket (ADR 0022).
    def peer_commands(self):
        for user in ("bob", "root", "alice"):
            self.local(
                f"peer-{user}", user, f"/usr/bin/python3 {TOOLS}/peer.py {self.socket}"
            )

    def step_helper_ro(self):
        self.stop_helper()
        self.start_helper("--read-only")

    def step_helper_stop(self):
        self.stop_helper()

    def step_smart(self):
        self.start_helper()
        self.local_commands(self.smart_commands)

    # A mirror of the two disks with SMART data, and what the helper reads there.
    def smart_commands(self):
        run("zpool create -m none drives mirror /dev/sda /dev/nvme0n1")
        for disk in ("sda", "nvme0n1", "vdc"):
            command = f"/usr/sbin/smartctl -n standby,3 -j -x -- /dev/{disk}"
            self.local(f"smart-{disk}", "root", command)

    def step_smart_done(self):
        run("zpool destroy drives")
        self.stop_helper()

    # Data errors: blocks overwritten while the pool was exported.
    def step_damage(self):
        run("zpool create -O compression=off -m /mnt/worn worn /dev/vdc")
        Path("/mnt/worn/data").write_bytes(os.urandom(64 << 20))
        run("zpool export worn")
        with Path("/dev/vdc").open("r+b") as disk:
            for offset in range(16 << 20, 200 << 20, 1 << 20):
                disk.seek(offset)
                disk.write(os.urandom(64 << 10))
        run("zpool import worn")
        run("zpool scrub -w worn")
        self.start_helper()

    def step_history(self):
        self.local_commands(
            lambda: self.local("history", "root", "/usr/sbin/zpool history worn")
        )


class Granted(Lab):
    """A running helper that may change tank/media and its descendants."""

    def prepare(self):
        prepare_media()

    def start(self):
        super().start()
        self.start_helper(GRANT)


class Datasets(Granted):
    """Snapshots, properties, creation and clones inside the grant."""

    def prepare(self):
        super().prepare()
        # A sibling shares the name prefix of the grant.
        run("zfs create tank/media-old")
        run("zfs snapshot -- tank/media/photos@taken")

    def step_plan(self):
        self.local_commands(self.plan_commands)

    # Previews as an SSH user would run them, next to the browser; root is refused.
    def plan_commands(self):
        plan = f"{ZINO} plan"
        self.local("plan-scrub", "alice", f"{plan} scrub start tank")
        self.local("plan-inherit", "alice", f"{plan} inherit tank/media compression")
        self.local(
            "plan-taken", "alice", f"{plan} snapshot tank/media@taken --recursive"
        )
        self.local("plan-root", "root", f"{plan} scrub start tank")

    def step_ssh_atime(self):
        run("zfs set atime=on tank")

    def step_replace_root(self):
        run("zfs rename tank/media tank/moved")
        run("zfs create tank/media")


# Bind the path of Zino's socket, as an account that wants to show a copied page.
TAKE = "import socket,sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])"


class Socket(Granted):
    """`serve` by hand on its socket: real logins, the printed tunnel and a second account."""

    KEYS = Path("/run/ssh")
    CONFIG = KEYS / "config"

    def prepare(self):
        super().prepare()
        fill_pool()

    def step_scrub(self):
        run("zpool scrub tank")

    def step_scrub_stop(self):
        run("zpool scrub -s tank")

    def log_in(self):
        """Without a runtime directory first, then through sshd."""
        if self.web.parent.exists():
            raise RuntimeError("alice has a runtime directory before her login")
        self.absent = self.attempt("alice")
        self.KEYS.mkdir(mode=0o755)
        key, keys = self.KEYS / "key", self.KEYS / "authorized_keys"
        run(f"ssh-keygen -q -t ed25519 -N '' -f {key}")
        shutil.copy(key.with_suffix(".pub"), keys)
        host = Path("/etc/ssh/ssh_host_ed25519_key.pub").read_text().strip()
        (self.KEYS / "known_hosts").write_text(f"[127.0.0.1]:2222 {host}\n")
        # The printed command names the host as it calls itself.
        self.CONFIG.write_text(f"""\
Host {output("hostname").strip()}
    HostName 127.0.0.1
    Port 2222
    IdentityFile {key}
    UserKnownHostsFile {self.KEYS}/known_hosts
    StrictHostKeyChecking yes
    BatchMode yes
    ExitOnForwardFailure yes
""")
        run(
            "/usr/sbin/sshd -f /dev/null -p 2222 -o ListenAddress=127.0.0.1 -o UsePAM=yes "
            "-o AuthenticationMethods=publickey -o StrictModes=no "
            f"-o AuthorizedKeysFile={keys} -o PidFile={self.KEYS}/pid"
        )
        # Whoever starts Zino is logged in meanwhile.
        self.session = self.ssh(f"ssh alice@{output('hostname').strip()} cat")
        wait_until("the runtime directory", self.web.parent.is_dir, delay=0.2)

    def ssh(self, command):
        """Run a command as printed, on what stands for the other computer."""
        ssh, *rest = words(command)
        return subprocess.Popen(
            [ssh, "-F", str(self.CONFIG), *rest],
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
        )

    def start(self):
        super().start()
        printed = re.search("^Connect +(ssh .*)$", self.SERVER_LOG.read_text(), re.M)
        self.printed = printed[1]
        self.tunnel = self.ssh(self.printed)
        listening = "ss -ltnH 'sport = :8080'"
        wait_until("the tunnel", lambda: "127.0.0.1" in output(listening), delay=0.2)

    @property
    def entrance(self):
        return "TCP:127.0.0.1:8080"

    def attempt(self, user, options=""):
        """A start that has to fail by itself."""
        command = as_user(user, f"timeout 10 {ZINO} serve {options}")
        result = subprocess.run(
            command, capture_output=True, text=True, check=False, env=CLEAN
        )
        return {
            "exit": result.returncode,
            "out": result.stdout,
            "err": result.stderr,
        }

    def ask(self, user):
        """The status and exit code of a request over the socket."""
        command = f"curl -s -m 5 -o /dev/null -w %{{http_code}} --unix-socket {self.web} http://localhost/login"
        command = words(command) if user == "root" else as_user(user, command)
        result = subprocess.run(command, capture_output=True, text=True, check=False)
        return [result.stdout, result.returncode]

    def take(self, user):
        command = [*as_user(user, "python3 -c"), TAKE, str(self.web)]
        result = subprocess.run(command, capture_output=True, text=True, check=False)
        return result.stderr.strip().split("\n")[-1]

    def step_facts(self):
        directory, web = self.web.parent.stat(), self.web.stat()
        self.cli = {
            "absent": self.absent,
            "printed": self.printed,
            "log": self.SERVER_LOG.read_text(),
            "path": str(self.web),
            "modes": [oct(directory.st_mode & 0o7777), oct(web.st_mode & 0o7777)],
            "owners": [directory.st_uid == web.st_uid == pwd.getpwnam("alice").pw_uid],
            "ports": output("ss -ltnpH").count('"zino"'),
        }

    def step_others(self):
        """bob, first as the host is, then with every permission he could be given."""
        closed = {user: self.ask(user) for user in ("alice", "root", "bob")}
        self.web.parent.chmod(0o755)
        self.web.chmod(0o666)
        opened = {user: self.ask(user) for user in ("alice", "root", "bob")}
        self.web.parent.chmod(0o700)
        self.web.chmod(0o600)
        self.cli = {
            "closed": closed,
            "opened": opened,
            "bob": pwd.getpwnam("bob").pw_uid,
            "log": self.SERVER_LOG.read_text(),
        }

    def step_second(self):
        second = self.attempt("alice")
        self.cli = {
            "second": second,
            "pid": self.server.pid,
            "answer": self.ask("alice"),
        }

    def step_kill(self):
        """The tunnel stays open and leads to the next `serve`."""
        self.server.kill()
        self.server.wait()
        self.tracer.wait()
        left = self.web.is_socket()
        refused = self.ask("alice")
        self.start_server()
        self.cli = {"left": left, "refused": refused, "answer": self.ask("alice")}

    def step_unsafe(self):
        """Stopped, nobody else can take the path, and nothing foreign there is replaced."""
        self.stop_server()
        gone = not self.web.exists()
        taken = self.take("bob")
        self.take("root")
        foreign = self.attempt("alice")
        self.web.unlink()
        self.web.symlink_to("/run/zino.sock")
        link = self.attempt("alice")
        stays = self.web.is_symlink()
        self.web.unlink()
        shutil.chown(self.web.parent, "bob")
        self.web.parent.chmod(0o755)
        owner = self.attempt("alice")
        self.web.parent.chmod(0o700)
        shutil.chown(self.web.parent, "alice")
        self.start_server()
        self.cli = {
            "gone": gone,
            "taken": taken,
            "foreign": foreign,
            "link": link,
            "stays": stays,
            "owner": owner,
        }

    def step_port(self):
        """A second one beside the socket, as on a desktop."""
        command = as_user("alice", f"{ZINO} serve --read-only --port 18090")
        with subprocess.Popen(command, stdout=subprocess.PIPE, text=True) as process:
            url = "http://127.0.0.1:18090/login"
            wait_until("the port", lambda: Packaged.curl(url) == ("200", 0), delay=0.2)
            process.send_signal(signal.SIGTERM)
            self.cli = {"log": process.communicate()[0], "exit": process.returncode}

    def finish(self):
        super().finish()
        for process in (self.tunnel, self.session):
            process.terminate()
            process.wait()
        os.kill(int((self.KEYS / "pid").read_text()), signal.SIGTERM)


class Mountpoint(Granted):
    """Paths that Zino refuses, and a filesystem that moves with its child."""

    SHARED = Path("/etc/exports.d/zino.exports")

    def prepare(self):
        super().prepare()
        run("zfs create tank/media/move")
        run("zfs create tank/media/move/child")
        (MEDIA / "move/child/note").write_text("kept\n")
        for name in ("full", "empty", "open", "owned", "mount"):
            Path("/mnt", name).mkdir()
        Path("/mnt/full/file").touch()
        Path("/mnt/open").chmod(0o777)
        shutil.chown("/mnt/owned", "alice", "alice")
        Path("/mnt/link").symlink_to("/mnt/empty")
        run("mount -t tmpfs tmpfs /mnt/mount")

    def step_share(self):
        self.SHARED.parent.mkdir(exist_ok=True)
        self.SHARED.write_text(f"{MEDIA}/move/child 10.20.0.0/24(ro)\n")

    def step_unshare(self):
        self.SHARED.unlink()

    def step_busy(self):
        self.busy = spawn_in(MEDIA / "move/child")

    def step_unbusy(self):
        terminate(self.busy)

    def step_where(self):
        self.cli = [str(note) for note in Path("/mnt").glob("**/note")]


class Lifecycle(Granted):
    """Comparison, file restore, destruction and rollback.

    The first pages are read without a helper.
    """

    def prepare(self):
        super().prepare()
        run("zfs snapshot -- tank/media@browser")
        run("zfs clone -- tank/media@browser tank/media/check")
        run("zfs create tank/media/old")
        run("zfs snapshot tank/media/old@one")
        run("zfs snapshot tank/media/old@two")
        self.prepare_docs()
        self.prepare_scripted()
        run("zfs create tank/media/marked")
        run("zfs snapshot tank/media/marked@replicate")
        run("zfs bookmark tank/media/marked@replicate tank/media/marked#send")
        run("zfs create tank/media/deferred")
        run("zfs snapshot tank/media/deferred@send")
        run("zfs clone tank/media/deferred@send tank/media/last-clone")
        run("zfs destroy -d tank/media/deferred@send")
        run("zfs snapshot tank/media@clean")
        # Two snapshots share a deleted file: only both together free it.
        run("zfs create -o compression=off tank/media/many")
        (MEDIA / "many/data").write_bytes(os.urandom(8 << 20))
        # The page lists the newest first, and by name within a second.
        run("zfs snapshot tank/media/many@c")
        run("zfs snapshot tank/media/many@a")
        (MEDIA / "many/data").unlink()
        run("zfs snapshot tank/media/many@kept")
        run("zfs create tank/media/busy")
        self.busy = spawn_in(MEDIA / "busy")

    def start(self):
        self.start_server()

    def step_helper(self):
        self.start_helper(GRANT)

    def prepare_scripted(self):
        """One dataset for the run with scripts."""
        note = MEDIA / "scripted/note"
        run("zfs create tank/media/scripted")
        shutil.chown(note.parent, "alice", "alice")
        note.write_text("kept\n")
        run("zfs snapshot tank/media/scripted@first")
        note.unlink()

    def prepare_docs(self):
        docs = MEDIA / "docs"
        run("zfs create -o acltype=posix tank/media/docs")
        # Restores need a directory that alice could write herself (ADR 0025).
        shutil.chown(docs, "alice", "alice")
        (docs / "closed").mkdir()
        (docs / "closed/file").touch()
        # Open to everyone, but below a directory that only root can enter.
        (docs / "private").mkdir(mode=0o700)
        (docs / "private/open").mkdir()
        (docs / "private/open").chmod(0o777)
        (docs / "private/open/file").touch()
        (docs / "sample.txt").write_text("before\n")
        saved = docs / "remove-me"
        saved.write_text("saved report\n")
        shutil.chown(saved, "alice", "alice")
        saved.chmod(0o640)
        os.utime(saved, ns=(saved.stat().st_atime_ns, 1600000000_123456789))
        for name in ("from-name", "privileged"):
            (docs / name).touch()
        (docs / "privileged").chmod(0o4755)
        (docs / "link").symlink_to("/etc/passwd")
        shared = docs / "shared"
        shared.write_text("for one account\n")
        shared.chmod(0o604)
        run(["setfacl", "-m", "u:1234:rw,g:1235:-", str(shared)])
        with (docs / "huge").open("wb") as file:
            file.truncate(1073741825)
        (docs / "project").mkdir()
        (docs / "project/file").touch()
        run("zfs snapshot tank/media/docs@before")
        run("zfs snapshot tank/media/docs@recovery")
        run(f"mount -t tmpfs -o size=1m tmpfs {docs}/project")
        (docs / "sample.txt").write_text("latest\n")
        (docs / "added name").touch()
        saved.unlink()
        (docs / "from-name").rename(docs / "to-name")
        run("zfs snapshot tank/media/docs@latest")
        (docs / "sample.txt").write_text("live\n")
        run("zfs hold keep tank/media/docs@latest")

    def step_restore_race(self):
        run(f"umount {MEDIA}/docs/project")
        (MEDIA / "docs/race").write_text("not replaced\n")

    def step_add_snapshot(self):
        run("zfs snapshot tank/media/photos@clean")

    def step_release(self):
        run("zfs release keep tank/media/docs@latest")

    def step_add_bookmark(self):
        run("zfs bookmark tank/media/docs@latest tank/media/docs#send")

    def step_remove_bookmark(self):
        run("zfs destroy tank/media/docs#send")

    def finish(self):
        terminate(self.busy)
        super().finish()


class Keys(Granted):
    """Encryption with passphrases and a key file, looking for leaked key material."""

    KEY = Path("/run/zino-keys/passphrase")

    def start(self):
        super().start()
        self.trace_helper()

    def step_busy(self):
        self.busy = spawn_in(MEDIA / "private")

    def step_unbusy(self):
        terminate(self.busy)

    def step_file_setup(self):
        self.KEY.parent.mkdir(mode=0o700)
        self.KEY.touch(mode=0o600)
        self.KEY.write_text((SEED / "key-input").read_text().splitlines()[0] + "\n")
        run(
            "zfs create -o encryption=on -o keyformat=passphrase "
            f"-o keylocation=file://{self.KEY} tank/media/key-file"
        )
        run("zfs unmount tank/media/key-file")
        run("zfs unload-key tank/media/key-file")
        self.KEY.chmod(0o644)

    def step_file_mode(self):
        self.KEY.chmod(0o400)

    def step_share_key(self):
        run("zfs snapshot tank/media/key-file@shared")
        run("zfs clone tank/media/key-file@shared tank/outside")

    # A clone that is mounted inside the filesystem it comes from, and one that stays unmounted.
    def step_family(self):
        inner = "tank/media/private/inner"
        run(f"zfs create {inner}")
        run("zfs create -u -o canmount=noauto tank/media/private/late")
        run(f"zfs snapshot {inner}@clone")
        place = f"-o mountpoint={MEDIA}/private/inner/clone"
        run(f"zfs clone {place} {inner}@clone tank/media/clone")

    def step_unmount_family(self):
        run("zfs unmount tank/media/clone")
        run("zfs unmount tank/media/private/inner")

    def step_family_gone(self):
        run("zfs destroy tank/media/clone")
        run("zfs destroy tank/media/private/late")
        run("zfs destroy -r tank/media/private/inner")

    def step_no_mount(self):
        run("zfs set canmount=off tank/media/private")

    def step_hold_load(self):
        run("zfs unload-key tank/media/private")
        run("zfs set canmount=on tank/media/private")
        wrap_zfs(HELD_LOAD)

    # The grant root is another dataset once the key is loaded.
    def step_replace_grant(self):
        (SLOW / "load").touch()
        wait_until("the loaded key", (SLOW / "loaded").exists, 100)
        run("zfs rename tank/media tank/moved")
        run(f"zfs create -u -o mountpoint={MEDIA} tank/media")
        run("zfs rename -u tank/moved/private tank/media/private")
        (SLOW / "replaced").touch()

    def finish(self):
        run("umount /usr/sbin/zfs")
        super().finish()
        self.finish_trace(self.key_tracer)


class Files(Granted):
    """Existing files get a new record size or compression while programs use them."""

    LIBRARY = MEDIA / "library"

    def prepare(self):
        super().prepare()
        run(
            "zfs create -o compression=off -o acltype=posix -o quota=100M "
            "tank/media/library"
        )
        files = self.LIBRARY
        (files / "many").mkdir(mode=0o750)
        (files / "text").write_bytes(b"zino rewrites this line.\n" * 400_000)
        (files / "random").write_bytes(os.urandom(6 << 20))
        for number in range(200):
            (files / f"many/{number}").write_text(f"{number}\n")
        with (files / "sparse").open("wb") as sparse:
            sparse.truncate(64 << 20)
        (files / "hard link").hardlink_to(files / "random")
        (files / "symlink").symlink_to("many/1")
        os.setxattr(files / "text", "user.origin", b"kept")
        run(["setfacl", "-m", "u:alice:r", str(files / "text")])
        os.chown(files / "many/2", 1234, 1235)
        (files / "many/2").chmod(0o4711)
        os.utime(files / "many/3", ns=(1, 1_234_567_890_123_456_789))
        self.saved = manifest(files)
        run("zfs snapshot tank/media/library@saved")
        (files / "text").write_bytes(b"zino keeps another line.\n" * 400_000)
        run("zpool sync tank")
        self.before = manifest(files)
        self.size = self.used()

    @staticmethod
    def used():
        return int(output("zfs get -Hpo value used tank/media/library"))

    def step_write(self):
        self.writer = (self.LIBRARY / "text").open("ab")

    def step_read(self):
        self.writer.close()
        self.check_files()
        # The original is writable again after the refused attempt.
        (self.LIBRARY / "probe").touch()
        (self.LIBRARY / "probe").unlink()
        self.reader = spawn_in(self.LIBRARY)

    def step_rollback(self):
        """By hand, while the copy waits. Programs keep their directory."""
        self.check_files()
        run("zfs snapshot tank/media/library@later")
        run("zfs rollback -r tank/media/library@saved")
        self.before = self.saved

    def step_unprotect_copy(self):
        if (
            output("zfs get -H -o value readonly tank/media/library-new").strip()
            != "on"
        ):
            raise RuntimeError("the verified copy is writable")
        run("zfs mount -o remount,rw tank/media/library-new")

    def step_leave(self):
        self.check_files()
        terminate(self.reader)

    def step_check(self):
        self.check_files()
        if output("zfs get -H -o value mounted tank/media/library-new").strip() != "no":
            raise RuntimeError("the unfinished copy is still mounted")
        (self.LIBRARY / "probe").touch()
        (self.LIBRARY / "probe").unlink()

    def step_smaller(self):
        self.check_files()
        run("zpool sync tank")
        if self.used() > self.size - (8 << 20):
            raise RuntimeError("the existing files were not compressed")

    def check_files(self):
        if manifest(self.LIBRARY) != self.before:
            raise RuntimeError("the files or their attributes changed")


class Interruption(Lab):
    """A native write outlives its helper and keeps the next one from writing (ADR 0030)."""

    def prepare(self):
        prepare_media()

    def start(self):
        super().start()
        wrap_zfs(HELD_SNAPSHOT)
        self.start_terminal()

    # The helper on a real terminal, so that Ctrl-C and a closed window can be tested.
    def start_terminal(self):
        helper = as_user("alice", f"sudo -n {ZINO} helper {GRANT}")
        with self.HELPER_LOG.open("ab") as log:
            self.terminal = subprocess.Popen(
                [sys.executable, str(SEED / "terminal.py"), *helper],
                stdout=log,
                stderr=subprocess.STDOUT,
            )
        # A killed helper leaves its socket file behind, so ask for an answer instead.
        hello = words(f"{sys.executable} {TOOLS}/peer.py {self.socket}")
        wait_until(
            "a helper that answers",
            lambda: (
                subprocess.run(hello, stdout=subprocess.DEVNULL, check=False).returncode
                == 0
            ),
            delay=0.2,
        )

    @staticmethod
    def helper_pids():
        found = output(f"pgrep -f '^{ZINO} helper {GRANT}$'", check=False)
        return [int(pid) for pid in found.split()]

    @staticmethod
    def native_write():
        return int((SLOW / "started").read_text())

    def interrupt(self, stop):
        """Stop the helper while its native write waits, then start another one."""
        started = SLOW / "started"
        wait_until(
            "the native write", lambda: started.exists() and started.read_text(), 100
        )
        write = self.native_write()
        stop()
        exit_code(self.terminal)
        wait_until("the helper to stop", lambda: not self.helper_pids())
        os.kill(write, 0)
        self.start_terminal()

    def step_ctrl_c(self):
        self.interrupt(lambda: self.terminal.send_signal(signal.SIGUSR1))

    def step_close(self):
        self.interrupt(self.terminal.kill)

    def step_kill(self):
        def kill_helper():
            for pid in self.helper_pids():
                os.kill(pid, signal.SIGKILL)

        self.interrupt(kill_helper)

    def step_release(self):
        process = Path(f"/proc/{self.native_write()}")
        # Its error text has a place, but no name that could stay behind (ADR 0058).
        errors = str((process / "fd/2").readlink())
        if not errors.startswith("/run/zino/") or not errors.endswith(" (deleted)"):
            raise RuntimeError(f"the native write reports to {errors}")
        (SLOW / "release").touch()
        wait_until("the native write to end", lambda: not process.exists(), 100)
        (SLOW / "release").unlink()
        (SLOW / "started").unlink()

    def finish(self):
        self.terminal.send_signal(signal.SIGUSR1)
        exit_code(self.terminal)
        run("umount /usr/sbin/zfs")


class Shares(Lab):
    """A client of this host with its own address in a network namespace."""

    SERVER = "10.99.0.1"
    CLIENT = "10.99.0.2"
    GRANT = SHARES

    def prepare(self):
        run("ip netns add client")
        run("ip link add zino0 type veth peer name eth0 netns client")
        run(f"ip address add {self.SERVER}/24 dev zino0")
        run("ip link set zino0 up")
        for command in (f"address add {self.CLIENT}/24 dev eth0", "link set eth0 up"):
            run(f"ip -n client {command}")

    def start(self):
        super().start()
        self.start_helper(self.GRANT)

    NAMESPACE = "nsenter --net=/run/netns/client"

    def client(self, command, user="root"):
        """What a command on the client reports. The mounts stay in this namespace."""
        prefix = f"{self.NAMESPACE} timeout 20"
        if user != "root":
            prefix += f" setpriv --reuid={user} --regid={user} --init-groups"
        result = subprocess.run(
            [*words(prefix), *words(command)], capture_output=True, check=False
        )
        out = result.stdout.decode(errors="replace").strip()
        err = result.stderr.decode(errors="replace").strip()
        return {"exit": result.returncode, "out": out, "err": err}

    def step_old_acl(self):
        """Leave an ACL that contradicts the mode, as OpenZFS keeps it while ACLs are off."""
        photos = MEDIA / "photos"
        run("zfs set acltype=posix tank/media/photos")
        run(f"setfacl -m u:bob:rwx {photos}")
        run("zfs inherit acltype tank/media/photos")
        photos.chmod(0o750)
        self.cli = {"mode": oct(photos.stat().st_mode & 0o7777)}

    def step_readers(self):
        self.cli = {}
        for user in ("alice", "bob"):
            command = as_user(user, f"ls {MEDIA}/photos")
            listed = subprocess.run(command, capture_output=True, check=False)
            self.cli[user] = listed.returncode == 0

    def step_shared(self):
        """alice makes a file, bob changes it: locally and over the network."""
        self.cli = {}
        for place, write in (("local", self.write_here), ("network", self.write_there)):
            file = MEDIA / "photos" / place
            exits = [write(user, file.name) for user in ("alice", "bob")]
            size = file.stat().st_size if file.exists() else None
            acl = output(f"getfacl -cn {file}", check=False).split()
            self.cli[place] = {"exits": exits, "size": size, "acl": acl}
            file.unlink(missing_ok=True)

    @staticmethod
    def write_here(user, name):
        command = as_user(user, f"tee -a {MEDIA}/photos/{name}")
        written = subprocess.run(
            command, input=b"line\n", stdout=subprocess.DEVNULL, check=False
        )
        return written.returncode

    def write_there(self, user, name):
        raise NotImplementedError

    OUTSIDE = Path("/run/zino-outside")

    def old_files(self):
        """Mode, owner and entries of files from before the permissions."""
        old = MEDIA / "photos/old"
        found = {"outside": self.OUTSIDE}
        for name in ("file", "script", "directory", "mount/file"):
            found[name] = old / name
        return {
            name: {
                "mode": oct(path.stat().st_mode & 0o7777),
                "owner": path.owner(),
                "acl": output(f"getfacl -cn {path}").split(),
            }
            for name, path in found.items()
        }

    def step_old(self):
        old = MEDIA / "photos/old"
        (old / "directory").mkdir(parents=True)
        (old / "mount").mkdir()
        run(f"mount -t tmpfs tmpfs {old}/mount")
        for path, mode in (
            (old / "file", 0o600),
            (old / "script", 0o700),
            (old / "mount/file", 0o600),
            (self.OUTSIDE, 0o600),
        ):
            path.write_text("line\n")
            path.chmod(mode)
        shutil.chown(old / "file", "bob")
        (old / "link").symlink_to(self.OUTSIDE)
        self.cli = self.old_files()

    def step_followed(self):
        self.cli = self.old_files() | {"exit": self.write_here("alice", "old/file")}
        run(f"umount {MEDIA}/photos/old/mount")
        shutil.rmtree(MEDIA / "photos/old")
        self.OUTSIDE.unlink()

    def step_helper_stop(self):
        self.stop_helper()

    def finish(self):
        run("ip netns delete client")


class Nfs(Shares):
    """NFS exports from the form to the client."""

    OWN = Path("/etc/exports.d/zino.exports")
    CONF = Path("/etc/nfs.conf.d/zino.conf")
    OTHER = Path("/etc/nfs.conf.d/zz-other.conf")
    # OpenZFS rewrites its own file whenever it mounts or unmounts a shared filesystem.
    OWN_FILES = (
        "/etc/exports.d",
        str(OWN),
        "/etc/exports.d/zfs.exports",
        "/etc/exports.d/zfs.exports.lock",
        "/etc/nfs.conf.d",
        str(CONF),
    )
    NAMES = ("photos", "locked", "native")
    EXPORTS = Path("/etc/exports")
    # Never hang on an export that ended.
    MOUNT = "-t nfs4 -o soft,timeo=20,retrans=1,lookupcache=none,noac"

    def prepare(self):
        prepare_media()
        run("zfs create tank/media/photos/raw")
        key = Path("/run/zino-share-key")
        key.touch(mode=0o600)
        key.write_text((SEED / "key-input").read_text().splitlines()[0] + "\n")
        run("systemctl start nfs-server")
        encrypted = (
            f"-o encryption=on -o keyformat=passphrase -o keylocation=file://{key}"
        )
        run(f"zfs create {encrypted} tank/media/locked")
        # Shared by OpenZFS alone.
        run(f"zfs create {encrypted} -o sharenfs=ro={self.CLIENT} tank/media/native")
        for name in self.NAMES:
            (MEDIA / name / "file").write_text(f"{name}\n")
        super().prepare()

    def step_client(self):
        """Mount each filesystem, read and write as two users, and leave again."""
        self.cli = {"active": Path("/var/lib/nfs/etab").read_text()}
        for name in self.NAMES:
            at = Path("/mnt/client") / name
            at.mkdir(parents=True, exist_ok=True)
            source = f"{self.SERVER}:{MEDIA}/{name}"
            mount = self.client(f"mount {self.MOUNT} {source} {at}")
            seen = {"mount": mount["exit"]}
            if mount["exit"] == 0:
                seen["file"] = self.client(f"cat {at}/file", "alice")["out"]
                seen["names"] = self.client(f"ls {at}", "alice")["out"].split()
                for user in ("alice", "root"):
                    written = self.client(f"touch {at}/by-{user}", user)
                    seen[user] = written["exit"] == 0
                    (MEDIA / name / f"by-{user}").unlink(missing_ok=True)
                run(f"umount -f {at}")
            self.cli[name] = seen

    def write_there(self, user, name):
        at = "/mnt/client/photos"
        run(f"{self.NAMESPACE} mount {self.MOUNT} {self.SERVER}:{MEDIA}/photos {at}")
        written = self.client(f"dd if=/etc/hostname of={at}/{name}", user)
        run(f"umount -f {at}")
        return written["exit"]

    def step_programs(self):
        """What a setuid program of alice from the network may do here, run by bob."""
        at = "/mnt/client/photos"
        run(f"{self.NAMESPACE} mount {self.MOUNT} {self.SERVER}:{MEDIA}/photos {at}")
        for command in (f"cp /usr/bin/id {at}/id", f"chmod 4755 {at}/id"):
            done = self.client(command, "alice")
            if done["exit"] != 0:
                raise RuntimeError(f"{command}: {done['err']}")
        run(f"umount -f {at}")
        program = MEDIA / "photos/id"
        if not program.stat().st_mode & 0o4000:
            raise RuntimeError("The client could not leave a setuid program.")
        ran = output(as_user("bob", f"{program} -nu")).strip()
        program.unlink()
        self.cli = {"alice": ran == "alice"}
        for name in ("photos", "photos/raw"):
            options = output(f"findmnt -no OPTIONS {MEDIA}/{name}").strip().split(",")
            self.cli[Path(name).name] = {"nosuid", "nodev"} <= set(options)

    def connect(self, version):
        """Mount with this version, which none of the other steps chooses."""
        options = f"-o vers={version},nolock,soft,timeo=20,retrans=1"
        source = f"{self.SERVER}:{MEDIA}/photos"
        run(f"{self.NAMESPACE} mount -t nfs {options} {source} /mnt/client/photos")

    def step_connect_3(self):
        self.connect("3")

    def step_connect_4_0(self):
        self.connect("4.0")

    def step_connect_4_2(self):
        self.connect("4.2")

    def step_disconnect(self):
        run("umount /mnt/client/photos")

    def step_server(self):
        """How the kernel's server runs, and Zino's file."""
        nfsd = Path("/proc/fs/nfsd")
        self.cli = {
            "threads": (nfsd / "threads").read_text().strip(),
            "versions": (nfsd / "versions").read_text().strip(),
            "own": self.CONF.read_text(),
        }

    def step_other_conf(self):
        self.OTHER.write_text("[nfsd]\nthreads=9\n")

    def step_no_other_conf(self):
        self.OTHER.unlink()

    # Later than every unit file, and it changes the number of threads after each start.
    IGNORE = Path("/run/systemd/system/nfs-server.service.d/zz.conf")

    def step_ignore_conf(self):
        self.IGNORE.parent.mkdir(parents=True)
        start = "/bin/sh -c 'echo 16 >/proc/fs/nfsd/threads'"
        self.IGNORE.write_text(f"[Service]\nExecStartPost={start}\n")
        run("systemctl daemon-reload")
        self.forget_starts()

    def step_obey_conf(self):
        self.IGNORE.unlink()
        run("systemctl daemon-reload")

    def step_edit_conf(self):
        with self.CONF.open("a") as file:
            file.write("port=2049\n")

    def step_hold(self):
        """Keep one mounted while the export ends."""
        at = "/mnt/client/photos"
        mount = f"mount {self.MOUNT} {self.SERVER}:{MEDIA}/photos {at}"
        read = f"cat {at}/file"
        self.cli = {"mount": self.client(mount), "read": self.client(read, "alice")}

    def step_held(self):
        self.cli = {"read": self.client("cat /mnt/client/photos/file", "alice")}
        run("umount -f -l /mnt/client/photos")

    def step_by_hand(self):
        """An export that the running server has not loaded."""
        with self.EXPORTS.open("a") as file:
            file.write(f"{MEDIA} {self.CLIENT}(rw,no_subtree_check)\n")

    def step_read_only_export(self):
        line = f"{MEDIA} {self.CLIENT}(rw,no_subtree_check)"
        text = self.EXPORTS.read_text()
        self.EXPORTS.write_text(text.replace(line, line.replace("(rw,", "(ro,")))

    def step_foreign(self):
        """A loaded export of the administrator."""
        with self.EXPORTS.open("a") as file:
            file.write(f"{MEDIA}/photos {self.CLIENT}(ro,insecure,no_subtree_check)\n")
        run("exportfs -ra")

    def step_foreign_gone(self):
        """Without its line, as the page says; the server still has it."""
        lines = self.EXPORTS.read_text().splitlines(keepends=True)
        kept = [line for line in lines if not line.startswith(f"{MEDIA}/photos ")]
        self.EXPORTS.write_text("".join(kept))

    def step_lock_native(self):
        # On Linux 7.0 the server can keep a filesystem busy without any client.
        self.restart_nfs()
        run("zfs unmount tank/media/native")
        run("zfs unload-key tank/media/native")

    def forget_starts(self):
        # systemd allows five in ten seconds, and the settings need as many.
        run("systemctl reset-failed")

    def restart_nfs(self):
        self.forget_starts()
        run("systemctl restart nfs-server")

    def step_restart(self):
        self.restart_nfs()

    def step_edit(self):
        with self.OWN.open("a") as file:
            file.write("# my own line\n")

    def finish(self):
        run("systemctl stop nfs-server")
        super().finish()


class Smb(Shares):
    """Samba shares from the form to the client, as two accounts."""

    MAIN = Path("/etc/samba/smb.conf")
    OWN = Path("/etc/samba/zino.conf")
    PEOPLE = ("passwd", "shadow", "group", "gshadow", "subuid", "subgid")
    OWN_FILES = (
        "/etc/samba",
        str(OWN),
        "/etc",
        "/etc/.pwd.lock",
        *(f"/etc/{name}{backup}" for name in PEOPLE for backup in ("", "-")),
    )
    INCLUDE = f"include = {OWN}\n"
    USERS = ("alice", "bob")
    GRANT = ACCOUNTS
    # The browser gives it to bob.
    WORD = "only for this guest"

    def prepare(self):
        prepare_media()
        (MEDIA / "photos/file").write_text("photos\n")
        run("systemctl start smbd")
        own = secrets.token_hex(16)
        run("smbpasswd -s -a alice", input=f"{own}\n{own}\n".encode())
        for user, word in zip(self.USERS, (own, self.WORD), strict=True):
            login = self.login(user)
            login.touch(mode=0o600)
            login.write_text(f"username = {user}\npassword = {word}\n")
        super().prepare()

    @staticmethod
    def login(user):
        return Path(f"/run/zino-smb-{user}")

    def smb(self, user, share="photos"):
        return f"smbclient //{self.SERVER}/{share} -A {self.login(user)}"

    def step_client(self):
        """Read and write as each account."""
        self.cli = {"own": self.OWN.read_text() if self.OWN.exists() else ""}
        for user in self.USERS:
            read = self.client([*words(self.smb(user)), "-c", "get file -"])
            put = f"put /etc/hostname by-{user}"
            written = self.client([*words(self.smb(user)), "-c", put])
            new = MEDIA / f"photos/by-{user}"
            self.cli[user] = {
                "read": read["exit"] == 0 and "photos" in read["out"].splitlines(),
                "write": written["exit"] == 0,
                "mode": oct(new.stat().st_mode & 0o7777) if new.exists() else None,
                "answer": read["out"][-300:] + read["err"][-300:],
            }
            new.unlink(missing_ok=True)

    def write_there(self, user, name):
        put = f"put /etc/hostname {name}"
        return self.client([*words(self.smb(user)), "-c", put])["exit"]

    def step_together(self):
        """The share made with its filesystem, and the filesystem whose share was refused."""
        (MEDIA / "inbox/file").write_text("inbox\n")
        self.cli = {}
        for user in self.USERS:
            smb = words(self.smb(user, "inbox"))
            read = self.client([*smb, "-c", "get file -"])
            written = self.client([*smb, "-c", f"put /etc/hostname by-{user}"])
            self.cli[user] = {
                "read": read["exit"] == 0 and "inbox" in read["out"].splitlines(),
                "write": written["exit"] == 0,
            }
        refused = MEDIA / "refused"
        self.cli["refused"] = {
            "mode": oct(refused.stat().st_mode & 0o7777),
            "acl": output(f"getfacl -cp {refused}").split(),
        }

    def step_given(self):
        """A filesystem of root with a file that is there before its share."""
        run("zfs create tank/media/given")
        (MEDIA / "given/file").write_text("given\n")
        (MEDIA / "given/file").chmod(0o644)

    def step_give(self):
        smb = words(self.smb("alice", "given"))
        read = self.client([*smb, "-c", "get file -"])
        put = "put /etc/hostname"
        self.cli = {
            "reads": "given" in read["out"].splitlines(),
            "writes": self.client([*smb, "-c", f"{put} new"])["exit"] == 0,
            "overwrites": self.client([*smb, "-c", f"{put} file"])["exit"] == 0,
            "mode": oct((MEDIA / "given/file").stat().st_mode & 0o7777),
        }

    def step_former(self):
        """A changed and a deleted file, both in a snapshot named after its time."""
        photos, public = MEDIA / "photos", MEDIA / "public"
        for name in ("changed", "deleted"):
            (photos / name).write_text("former\n")
        now = time.gmtime()
        run(
            f"zfs snapshot tank/media/photos@auto-{time.strftime('%Y-%m-%d-%H%M', now)}"
        )
        run("zfs snapshot tank/media/photos@before-upgrade")
        self.token = time.strftime("@GMT-%Y.%m.%d-%H.%M.00", now)
        (photos / "changed").write_text("current\n")
        (photos / "deleted").unlink()
        # Only the share keeps a guest from writing here.
        public.mkdir()
        public.chmod(0o777)
        (public / "file").write_text("public\n")

    def step_start_avahi(self):
        run("systemctl start avahi-daemon")

    def step_options(self):
        """Former versions as alice, both shares as a guest, and what Macs are told."""
        photos = words(self.smb("alice"))
        guest = {
            share: [*words(f"smbclient //{self.SERVER}/{share} -N")]
            for share in ("media", "photos")
        }
        asked = {
            "current": [*photos, "-c", "get changed -"],
            "changed": [*photos, "-c", f"get {self.token}\\changed -"],
            "deleted": [*photos, "-c", f"get {self.token}\\deleted -"],
            "written": [*photos, "-c", f"put /etc/hostname {self.token}\\changed"],
            "guest_reads": [*guest["media"], "-c", "get public\\file -"],
            "guest_writes": [*guest["media"], "-c", "put /etc/hostname public\\new"],
            "guest_elsewhere": [*guest["photos"], "-c", "ls"],
        }
        self.cli = {name: self.client(command) for name, command in asked.items()}
        self.cli["announced"] = self.client(["python3", "-c", TIME_MACHINES])["out"]

    def step_people(self):
        """The account that the browser created."""
        _, _, uid, *_, home, shell = output("getent passwd carol").strip().split(":")
        self.cli = {
            "uid": int(uid),
            "shell": shell,
            "home": Path(home).exists(),
            "password": output("getent shadow carol").split(":")[1],
            "groups": output("id -nG carol").split(),
        }

    def step_sudo(self):
        """Debian lets Samba set Linux passwords too."""
        if "unix password sync = yes" not in self.MAIN.read_text():
            raise RuntimeError("smb.conf does not have the default of Debian")
        run("gpasswd --add carol sudo")

    def step_no_sync(self):
        """The line that the page shows."""
        text = self.MAIN.read_text()
        self.MAIN.write_text(text.replace("password sync = yes", "password sync = no"))
        run("smbcontrol smbd reload-config")

    def step_include_early(self):
        """In the middle of [global], where it takes the settings after it along."""
        text = self.MAIN.read_text()
        self.MAIN.write_text(text.replace("[global]\n", f"[global]\n{self.INCLUDE}", 1))

    def step_include(self):
        """Where the page says."""
        text = self.MAIN.read_text().replace(self.INCLUDE, "")
        self.MAIN.write_text(text + self.INCLUDE)

    def step_unmount_photos(self):
        run("zfs unmount tank/media/photos")

    def step_mount_photos(self):
        run("zfs mount tank/media/photos")

    def step_group(self):
        """Let a group write as well."""
        run("chmod g+w /mnt/media/photos")

    def step_hold(self):
        """Keep a client connected while the share ends."""
        self.held = subprocess.Popen(
            [*words(self.NAMESPACE), *words(self.smb("alice"))],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
        self.held.stdin.write(b"get file -\n")
        self.held.stdin.flush()
        time.sleep(2)

    def step_held(self):
        out, _ = self.held.communicate(b"get file -\nquit\n", timeout=30)
        text = out.decode(errors="replace")
        self.cli = {"reads": text.count("photos\n"), "answer": text[-600:]}

    FOREIGN = (
        "[photos]\npath = /mnt/media/photos\ncomment = by hand\n"
        "valid users = alice\nread only = no\nforce user = bob\n"
    )

    def step_foreign(self):
        """A share of the administrator; the line of Zino stays the last one."""
        text = self.MAIN.read_text()
        self.MAIN.write_text(text.replace(self.INCLUDE, self.FOREIGN + self.INCLUDE))
        run("smbcontrol smbd reload-config")

    def step_foreign_gone(self):
        self.MAIN.write_text(self.MAIN.read_text().replace(self.FOREIGN, ""))

    def step_stop_smbd(self):
        run("systemctl stop smbd")

    def step_restart(self):
        run("systemctl restart smbd")

    def step_edit(self):
        with self.OWN.open("a") as file:
            file.write("# my own line\n")

    def finish(self):
        texts = [*self.logs(), output("journalctl --no-pager")]
        forms = (self.WORD, self.WORD.encode().hex())
        if any(form in text for form in forms for text in texts):
            sys.exit("Found an SMB password in a log.")
        run("systemctl stop smbd")
        super().finish()


# The units of the package, except for path, port and options, with their logs where the harness
# reads them.
SOCKET = """\
[Socket]
ListenStream=
ListenStream={address}
"""
UNIT = """\
[Service]
EnvironmentFile=
EnvironmentFile=/run/zino.options
ExecStart=
ExecStart={command}
StandardOutput=append:{log}
StandardError=append:{log}
"""


class Unit:
    """A service with the methods the harness uses on a process."""

    def __init__(self, name):
        self.name = name

    def show(self, name):
        return int(output(f"systemctl show -P {name} {self.name}"))

    @property
    def pid(self):
        return self.show("MainPID")

    def poll(self):
        return None if self.pid else self.wait()

    def send_signal(self, _):
        run(f"systemctl stop {self.name}")

    def wait(self):
        return self.show("ExecMainStatus")


class Packaged(Granted):
    """`serve` and its helper as the package runs them: its account, its units, their sandbox."""

    USER = "zino"
    SERVE_OPTIONS = ""
    OPTIONS = Path("/run/zino.options")
    UNITS = Path("/run/systemd/system")

    def prepare(self):
        super().prepare()
        run(f"systemd-sysusers {SEED}/zino.sysusers")
        self.UNITS.mkdir(exist_ok=True)
        for unit in ("zino.socket", "zino.service", "zino-helper.service"):
            file = unit if unit.startswith("zino.") else f"zino.{unit}"
            shutil.copy(SEED / file, self.UNITS / unit)
        serve = f"{ZINO} serve $SERVE_OPTIONS"
        helper = f"{ZINO} helper --user zino $HELPER_OPTIONS"
        self.change("zino.service", UNIT.format(command=serve, log=self.SERVER_LOG))
        self.change(
            "zino-helper.service", UNIT.format(command=helper, log=self.HELPER_LOG)
        )
        self.listen(f"127.0.0.1:{self.port}")
        self.allow("")

    def log_in(self):
        """A service has no runtime directory."""

    @property
    def entrance(self):
        return f"TCP:127.0.0.1:{self.port}"

    def change(self, unit, text):
        directory = self.UNITS / f"{unit}.d"
        directory.mkdir(exist_ok=True)
        (directory / "lab.conf").write_text(text)
        run("systemctl daemon-reload")

    def listen(self, address):
        self.change("zino.socket", SOCKET.format(address=address))

    def allow(self, options):
        self.OPTIONS.write_text(
            f"SERVE_OPTIONS={self.SERVE_OPTIONS}\nHELPER_OPTIONS={options}\n"
        )

    def start_server(self):
        # Fast restarts would run into the limit of systemd.
        run("systemctl reset-failed")
        run("systemctl start zino.socket zino.service")
        self.watch()

    def watch(self):
        """Wait for an answer of the new process and trace it."""
        url = f"http://127.0.0.1:{self.port}/login"
        wait_until("an answer", lambda: self.curl(url) == ("200", 0), delay=0.2)
        self.server = Unit("zino.service")
        pid = self.server.pid
        calls = "-s 0 -e trace=accept4,connect,sendto,sendmsg"
        self.tracer = trace(pid, calls, f"/run/strace.{pid}")

    def start_helper(self, options=""):
        self.allow(options)
        run("systemctl start zino-helper.service")
        self.helper = Unit("zino-helper.service")
        wait_until("the helper socket", self.socket.is_socket, delay=0.2)

    @staticmethod
    def curl(*arguments, into="/dev/null"):
        """The status of the answer, or 000, and the exit code of curl."""
        command = ["curl", "-s", "-o", into, "-w", "%{http_code}", "-m", "10"]
        result = subprocess.run(
            [*command, *arguments], stdout=subprocess.PIPE, check=False
        )
        return result.stdout.decode(), result.returncode


class SignIn(Packaged):
    """Accounts of the host sign in to a service that cannot check them itself."""

    # All with the password of alice, who has no role either.
    GROUPS = (
        ("carol", "sudo"),
        ("vera", "zino-viewer"),
        ("locked", "sudo"),
        ("expired", "sudo"),
        ("renew", "sudo"),
    )

    def prepare(self):
        super().prepare()
        run("zfs create tank/second")
        run("zfs create tank/outside")
        for user, group in self.GROUPS:
            run(f"useradd --create-home --shell /bin/bash --groups {group} {user}")
        password = (SEED / "password").read_text().strip()
        users = ("root", "zino", *(user for user, _ in self.GROUPS))
        lines = "".join(f"{user}:{password}\n" for user in users)
        run("chpasswd", input=lines.encode())
        run("usermod --lock locked")
        run("chage --expiredate 1 expired")
        run("chage --lastday 0 renew")

    def start(self):
        self.start_server()
        self.start_helper(f"{GRANT} --datasets tank/second --datasets tank/late")

    def step_late(self):
        run("zfs create tank/late")

    def step_wrong_grants(self):
        self.local_commands(self.wrong_grants)

    # None of them gets as far as the socket of the running helper.
    def wrong_grants(self):
        helper = f"{ZINO} helper --user"
        self.local("invalid", "root", f"{helper} zino --datasets tank//media")
        self.local("unknown", "root", f"{helper} nobody-here")
        self.local("root", "root", f"{helper} root")
        # Her sudo rule names the plain helper only.
        self.local("sudo", "alice", f"sudo -n {helper} zino")

    def step_demote(self):
        run("gpasswd --delete carol sudo")

    def step_helper_stop(self):
        self.stop_helper()

    def step_helper_ro(self):
        self.start_helper("--read-only")

    def finish(self):
        if self.secrets_in("password", output("journalctl --no-pager")):
            sys.exit("Found a password in the journal.")
        super().finish()


class Settings(Packaged):
    """Settings of three people in their homes, written with the rights of each."""

    HOST = Path("/etc/zino/config.toml")
    FILE = ".config/zino/config.toml"
    PEOPLE = (("carol", "sudo"), ("vera", "zino-viewer"), ("nohome", "sudo"))

    def prepare(self):
        super().prepare()
        password = (SEED / "password").read_text().strip()
        for user, group in self.PEOPLE:
            home = "--no-create-home" if user == "nohome" else "--create-home"
            run(f"useradd {home} --shell /bin/bash --groups {group} {user}")
            run("chpasswd", input=f"{user}:{password}\n".encode())
        self.HOST.parent.mkdir()

    def start(self):
        self.start_server()
        self.start_helper()

    def own(self, user="carol"):
        return Path("/home") / user / self.FILE

    def look(self):
        self.cli = {"host": self.HOST.read_text() if self.HOST.exists() else None}
        for user, _ in self.PEOPLE:
            path = self.own(user)
            if not path.exists():
                self.cli[user] = None
                continue
            facts = path.stat()
            above = path.parent.parent.stat()
            self.cli[user] = {
                "text": path.read_text(),
                "owner": path.owner(),
                "group": path.group(),
                "mode": f"{facts.st_mode & 0o777:o}",
                "above": f"{above.st_mode & 0o777:o}",
                "beside": sorted(entry.name for entry in path.parent.iterdir()),
                "link": path.is_symlink() or path.parent.is_symlink(),
            }

    def step_look(self):
        self.look()

    def step_host(self):
        """The administrator chooses for everybody."""
        self.HOST.write_text('[appearance]\ntheme = "nord"\ntext_size = "large"\n')

    def step_edit(self):
        """Carol uses an editor and shares her file with her group."""
        path = self.own()
        path.write_text(f"# mine\n{path.read_text()}later = 1 # not yet\n")
        path.chmod(0o640)
        self.look()

    def swap(self, path, target):
        """Carol replaces something of hers with a link."""
        path.rename(path.with_suffix(".aside"))
        path.symlink_to(target)
        self.look()

    def swap_back(self, path):
        path.unlink()
        path.with_suffix(".aside").rename(path)

    def step_link(self):
        self.swap(self.own(), self.HOST)

    def step_link_gone(self):
        self.swap_back(self.own())

    def step_link_above(self):
        self.swap(self.own().parent, self.HOST.parent)

    def step_link_above_gone(self):
        self.swap_back(self.own().parent)

    def step_foreign(self):
        """A file of someone else in a directory of hers."""
        shutil.chown(self.own(), "root")
        self.look()

    def step_foreign_gone(self):
        shutil.chown(self.own(), "carol")

    def step_slow(self):
        """The next file waits before it takes the place of the old one."""
        waits = (
            "-e trace=renameat,renameat2 -e inject=renameat,renameat2:delay_enter=60s"
        )
        self.slow = trace(self.helper.pid, waits, "/run/strace.slow")

    def step_kill(self):
        waiting = self.own().with_name(".config.toml.zino")
        wait_until("the new file", waiting.exists, tries=200)
        before = self.helper.pid
        run("systemctl kill -s KILL --kill-whom=main zino-helper.service")
        self.slow.wait()

        def ready():
            return self.helper.pid not in (0, before) and self.socket.is_socket()

        wait_until("the next helper", ready, tries=200)
        self.look()


# Another account tries to take the port until its input ends.
THIEF = """\
import errno, os, select, socket, sys
taken = tries = 0
while not select.select([0], [], [], 0.005)[0]:
    with socket.socket() as thief:
        thief.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            thief.bind(("127.0.0.1", int(sys.argv[1])))
            thief.listen()
            taken += 1
        except OSError as error:
            assert error.errno == errno.EADDRINUSE, error
    tries += 1
print(tries, taken)
"""


class Service(Packaged):
    """`serve` run by systemd: its socket, its state directory and an external address."""

    SERVE_OPTIONS = "--origin https://nas.example"
    STATE = Path("/var/lib/zino")
    HISTORY = STATE / "history.json"

    def prepare(self):
        super().prepare()
        run("usermod --append --groups sudo alice")
        # Neither zino nor alice could write here.
        closed = MEDIA / "closed"
        closed.mkdir(mode=0o700)
        (closed / "report").write_text("saved\n")
        run("zfs snapshot tank/media@saved")
        Path("/etc/modprobe.d/zfs.conf").write_text("options zfs zfs_txg_timeout=9\n")
        run("systemctl enable --now cron.service zfs-scrub-monthly@tank.timer")

    def step_grant_restore(self):
        self.stop_helper()
        self.start_helper(f"{GRANT} --restore")

    def step_restored(self):
        copy = MEDIA / "closed/restored"
        self.cli = {"text": copy.read_text(), "mode": copy.stat().st_mode & 0o7777}
        # Only root names the service whose restores need no right of the person.
        self.local("sudo", "root", f"{ZINO} helper --user alice {GRANT} --restore")

    def step_helper_stop(self):
        self.stop_helper()

    def stop_all(self):
        """With the socket, or a waiting browser would start the service again."""
        run("systemctl stop zino.socket")
        self.stop_server()

    def step_restart(self):
        """Restarts under load: every request is answered and nobody gets the port."""
        url = f"http://127.0.0.1:{self.port}/login"
        thief = subprocess.Popen(
            [*as_user("bob", "python3 -c"), THIEF, self.port],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )
        answers = []
        for _ in range(3):
            before = self.server.pid
            restart = subprocess.Popen(words("systemctl restart zino.service"))
            while restart.poll() is None:
                answers.append(self.curl(url))
            answers.append(self.curl(url))
            self.finish_trace(self.tracer)
            if self.server.pid == before:
                raise RuntimeError("the service did not restart")
            self.watch()
        tries, taken = map(int, thief.communicate()[0].split())
        self.cli = {
            "requests": len(answers),
            "lost": [answer for answer in answers if answer != ("200", 0)],
            "tries": tries,
            "taken": taken,
        }

    def step_pause(self):
        """Longer than two points of the shortest range."""
        self.stop_all()
        time.sleep(65)
        self.start_server()

    def step_kill(self):
        saved = self.HISTORY.stat().st_mtime_ns
        run("systemctl kill -s KILL zino.service")
        self.tracer.wait()
        self.watch()
        self.cli = {"same_file": self.HISTORY.stat().st_mtime_ns == saved}

    def step_full(self):
        """The directory has no room for the history."""
        self.stop_all()
        run(f"mount -t tmpfs -o size=4k,mode=0777 tmpfs {self.STATE}")
        (self.STATE / "other").write_bytes(bytes(4096))
        self.start_server()
        self.stop_all()
        left = [path.name for path in self.STATE.iterdir()]
        run(f"umount {self.STATE}")
        self.start_server()
        self.cli = {"left": left, "log": self.SERVER_LOG.read_text()}

    def step_damage(self):
        self.stop_all()
        text = self.HISTORY.read_text()
        self.HISTORY.write_text(text[: len(text) // 2])
        self.start_server()
        self.cli = {"log": self.SERVER_LOG.read_text()}

    def step_proxy(self):
        """HTTPS in front of the same port. curl keeps the rules for secure cookies."""
        work = Path("/run/proxy")
        work.mkdir(mode=0o700)
        pem, jar, form = work / "pem", work / "jar", work / "form"
        subject = "-subj /CN=nas.example -addext subjectAltName=DNS:nas.example"
        run(
            f"openssl req -x509 -newkey rsa:2048 -nodes -days 2 {subject} -keyout {work}/key -out {work}/cert",
            stderr=subprocess.DEVNULL,
        )
        pem.write_text((work / "key").read_text() + (work / "cert").read_text())
        password = (SEED / "password").read_text().strip()
        form.write_text(f"user=alice&password={password}")
        tls = f"OPENSSL-LISTEN:443,bind=127.0.0.1,reuseaddr,fork,cert={pem},verify=0"
        proxy = subprocess.Popen(words(f"socat {tls} TCP:127.0.0.1:{self.port}"))
        wait_until("the proxy", lambda: "443" in output("ss -ltnH 'sport = :443'"))
        hosts = ("nas.example:443", "other.example:443", f"nas.example:{self.port}")
        names = " ".join(f"--resolve {host}:127.0.0.1" for host in hosts)
        common = words(f"{names} --cacert {work}/cert -b {jar} -c {jar}")
        nas, other = "https://nas.example", "https://other.example"

        def ask(*arguments, **options):
            return self.curl(*common, *arguments, **options)[0]

        def login(origin):
            return ask("-H", f"Origin: {origin}", "-d", f"@{form}", f"{nas}/login")

        events = work / "events"
        self.cli = {
            "refused": login(other),
            "login": login(nas),
            "page": ask(f"{nas}/"),
            # The stream stays open, so curl ends it after the first events.
            "events": ask("-m", "3", f"{nas}/api/v1/metrics", into=events),
            "event": "event: metrics" in events.read_text(),
            "other": ask("-k", f"{other}/login"),
            "forwarded": ask(
                "-k", "-H", "X-Forwarded-Host: nas.example", f"{other}/login"
            ),
            "plain": ask(f"http://nas.example:{self.port}/"),
            # curl notes the attribute in the fourth column.
            "secure": "\tTRUE\t0\tzino_session" in jar.read_text(),
            "logout": ask("-H", f"Origin: {nas}", "-d", "", f"{nas}/logout"),
            "after": ask(f"{nas}/"),
        }
        terminate(proxy)
        shutil.rmtree(work)

    def step_outside(self):
        """A socket unit for the whole network."""
        self.stop_all()
        self.listen(f"0.0.0.0:{self.port}")
        run("systemctl reset-failed")
        run("systemctl start zino.socket")
        answer = self.curl(f"http://127.0.0.1:{self.port}/login")
        state = "systemctl show -P ActiveState zino.service"
        wait_until("the refusal", lambda: "failed" in output(state), delay=0.2)
        run("systemctl stop zino.socket zino.service")
        self.cli = {"answer": answer[0], "log": self.SERVER_LOG.read_text()}
        self.listen(f"127.0.0.1:{self.port}")
        self.start_server()


class Module(Packaged):
    """Parameters of the ZFS module: tried, saved, taken back and read again by the module."""

    PARAMETERS = Path("/sys/module/zfs/parameters")
    CONFIGURATION = Path("/etc/modprobe.d")
    OWN = CONFIGURATION / "zino.conf"
    LATER = CONFIGURATION / "zz.conf"
    LEFT = CONFIGURATION / ".zino.conf.new"
    TARGET = Path("/run/target")
    OWN_FILES = (str(CONFIGURATION), str(OWN))
    WATCHED = (
        "zfs_txg_timeout",
        "zfs_sha256_impl",
        "zfs_vdev_raidz_impl",
        "zio_taskq_read",
        "zfs_arc_max",
        "zfs_arc_min",
        "zfs_arc_average_blocksize",
    )
    slow = None

    def prepare(self):
        super().prepare()
        run("usermod --append --groups sudo alice")

    def start(self):
        self.start_server()
        self.start_helper("--module-parameters")

    def look(self):
        limits = Path("/proc/spl/kstat/zfs/arcstats").read_text().split("\n")
        limits = {line.split()[0]: line.split()[2] for line in limits[2:] if line}
        self.cli = {
            **{n: (self.PARAMETERS / n).read_text().strip() for n in self.WATCHED},
            "c_max": limits["c_max"],
            "c_min": limits["c_min"],
            "own": self.OWN.read_text() if self.OWN.exists() else None,
            "mode": output(f"stat -c %U:%a {self.OWN}", check=False).strip(),
            "left": self.LEFT.is_symlink(),
        }

    def step_look(self):
        self.look()

    def reload(self):
        """What a restart does to a module that no boot image holds."""
        run("systemctl stop zfs-zed.service")
        run("zpool export tank")

        # A reading of Zino may hold the module for a moment.
        def unloaded():
            command = words("modprobe -r zfs")
            return subprocess.run(command, check=False).returncode == 0

        wait_until("the module to unload", unloaded, delay=0.2)
        run("modprobe zfs")
        run("udevadm settle")
        run("zpool import -d /dev/mapper tank")
        run("systemctl start zfs-zed.service")

    def step_reload(self):
        self.reload()
        self.look()

    def step_word(self):
        """A word that the running module takes and its start does not."""
        (self.PARAMETERS / "zfs_vdev_raidz_impl").write_text("sse2")

    def step_later(self):
        self.LATER.write_text("options zfs zfs_txg_timeout=7\n")

    def step_later_gone(self):
        self.LATER.unlink()

    def step_by_hand(self):
        self.saved = self.OWN.read_text()
        self.OWN.write_text(f"{self.saved}# mine\n")

    def step_by_hand_gone(self):
        self.OWN.write_text(self.saved)

    def step_left_over(self):
        """As if a killed helper left its file, and someone put a link there."""
        self.TARGET.write_text("untouched\n")
        self.LEFT.symlink_to(self.TARGET)

    def step_target(self):
        self.look()
        self.cli["target"] = self.TARGET.read_text()

    def step_slow(self):
        """The module takes its time with one parameter."""
        path = self.PARAMETERS / "zio_taskq_read"
        inject = f"-f -qq -P {path} -e trace=write -e inject=write:delay_enter=30000000"
        self.slow = subprocess.Popen(
            words(f"strace {inject} -o /run/slow -p {self.helper.pid}")
        )
        time.sleep(1)

    def step_kill(self):
        """Kill the helper while it waits for that parameter."""
        timeout = self.PARAMETERS / "zfs_txg_timeout"
        wait_until("the first value", lambda: timeout.read_text() == "21\n", tries=200)
        before = self.helper.pid
        run("systemctl kill -s KILL zino-helper.service")
        exit_code(self.slow)

        # systemd starts it again after a wrong end.
        def ready():
            return self.helper.pid not in (0, before) and self.socket.is_socket()

        wait_until("the next helper", ready, delay=0.2)
        self.look()

    def step_without_zino(self):
        run("systemctl stop zino.socket")
        self.stop_server()
        self.stop_helper()
        self.reload()
        self.look()
        self.start_server()
        self.start_helper(GRANT)


class Schedules(Packaged):
    """Timers of OpenZFS instead of Debian's cron job, and what systemd makes of them."""

    UNITS_OF_HOST = Path("/etc/systemd/system")
    WANTS = UNITS_OF_HOST / "timers.target.wants"
    WEEKLY = "zfs-scrub-weekly@tank.timer"
    MONTHLY = "zfs-scrub-monthly@tank.timer"
    TRIM = "zfs-trim-monthly@tank.timer"
    TIME = UNITS_OF_HOST / f"{MONTHLY}.d/zino.conf"
    TRIM_TIME = UNITS_OF_HOST / f"{TRIM}.d/zino.conf"
    OWN_FILES = (
        str(UNITS_OF_HOST),
        str(WANTS),
        str(WANTS / WEEKLY),
        str(WANTS / MONTHLY),
        str(TIME.parent),
        str(TIME),
        str(WANTS / TRIM),
        str(TRIM_TIME.parent),
        str(TRIM_TIME),
    )
    STAMPS = Path("/var/lib/systemd/timers")
    CHANGED = UNITS_OF_HOST / "zfs-scrub-monthly@.timer.d"
    PROPERTY = "org.debian:periodic-scrub"

    def prepare(self):
        super().prepare()
        run("usermod --append --groups sudo alice")
        run("systemctl enable --now cron.service")
        fill_pool()

    def start(self):
        # Setting the property waits and then fails while the harness holds it.
        wrap_zfs(f"""\
if [[ "$*" == *{self.PROPERTY}=* && -e {SLOW}/hold ]]; then
    echo $$ >{SLOW}/started
    until [[ -e {SLOW}/release ]]; do sleep 0.1; done
    exit 1
fi
""")
        wrap_reload()
        self.start_server()
        self.start_helper("--schedules")

    def look(self):
        def ask(timer, key):
            return output(f"systemctl show -P {key} {timer}").strip()

        listed = json.loads(output("systemctl list-timers --all --output=json"))
        nexts = {timer["unit"]: timer["next"] for timer in listed}
        self.cli = {
            "now": time.time(),
            "property": output(f"zfs get -H -o value {self.PROPERTY} tank").strip(),
            "scrub": output(
                "systemctl is-active zfs-scrub@tank.service", False
            ).strip(),
            "time": self.TIME.read_text() if self.TIME.exists() else None,
            "scanning": "scrub in progress" in output("zpool status tank"),
        }
        timers = {"weekly": self.WEEKLY, "monthly": self.MONTHLY, "trim": self.TRIM}
        for name, timer in timers.items():
            self.cli[name] = {
                "on": [ask(timer, "UnitFileState"), ask(timer, "ActiveState")],
                "next": (nexts.get(timer) or 0) / 1_000_000,
            }
        trim = output("zfs get -H -o value org.debian:periodic-trim tank").strip()
        text = self.TRIM_TIME.read_text() if self.TRIM_TIME.exists() else None
        self.cli["trim"] |= {"property": trim, "time": text}

    def step_look(self):
        self.look()

    def step_old_stamp(self):
        """As if the timer had last been on 40 days ago."""
        run(f"touch -d '-40 days' {self.STAMPS / f'stamp-{self.MONTHLY}'}")

    def step_new_stamp(self):
        """As if the timer had just run, so that it catches nothing up."""
        run(f"touch {self.STAMPS / f'stamp-{self.MONTHLY}'}")

    def step_hold(self):
        (SLOW / "hold").touch()

    def step_hold_reload(self):
        (SLOW / "hold-reload").touch()

    def step_kill(self):
        """Kill the helper while the second command, or the first reload, waits."""
        started = SLOW / "started"
        wait_until("the second command", started.exists, tries=200)
        before = self.helper.pid
        run("systemctl kill -s KILL --kill-whom=main zino-helper.service")
        (SLOW / "release").touch()

        # systemd starts it again after a wrong end.
        def ready():
            return self.helper.pid not in (0, before) and self.socket.is_socket()

        wait_until("the next helper", ready, tries=200)
        for name in ("hold", "hold-reload", "started", "release"):
            (SLOW / name).unlink(missing_ok=True)
        self.look()

    def step_by_hand(self):
        with self.TIME.open("a") as file:
            file.write("Persistent=false\n")
        run("systemctl daemon-reload")

    def step_by_hand_gone(self):
        shutil.rmtree(self.TIME.parent)
        run("systemctl daemon-reload")
        self.look()

    def step_cron_stop(self):
        run("systemctl stop cron.service")

    def step_cron_start(self):
        run("systemctl start cron.service")
        self.look()

    def step_drop_in(self):
        self.CHANGED.mkdir(exist_ok=True)
        text = "[Timer]\nOnCalendar=\nOnCalendar=*-*-15 04:00:00\n"
        (self.CHANGED / "later.conf").write_text(text)
        run("systemctl daemon-reload")

    def step_drop_in_gone(self):
        shutil.rmtree(self.CHANGED)
        run("systemctl daemon-reload")

    def step_mask(self):
        run("systemctl mask zfs-scrub-monthly@.timer")

    def step_unmask(self):
        run("systemctl unmask zfs-scrub-monthly@.timer")
        # systemd stopped the running timer when its template was gone.
        run(f"systemctl restart {self.MONTHLY}")

    def step_scrub(self):
        run("systemctl start --no-block zfs-scrub@tank.service")
        in_progress = "scrub in progress"
        wait_until("the scrub", lambda: in_progress in output("zpool status tank"))
        self.look()

    def step_scrub_pause(self):
        self.end_scrub("-p")

    def step_scrub_cancel(self):
        self.end_scrub("-s")

    def end_scrub(self, how):
        """`zpool scrub -w` ends well, although the scrub did not finish."""
        said = output(f"zpool scrub {how} tank", False, subprocess.STDOUT)

        def state():
            unit = "zfs-scrub@tank.service"
            keys = ("ActiveState", "Result")
            return [output(f"systemctl show -P {key} {unit}").strip() for key in keys]

        for _ in range(60):
            if state()[0] == "inactive":
                break
            time.sleep(1)
        scan = said + output("zpool status tank")
        self.cli = {"unit": state(), "scan": scan}

    def step_without_zino(self):
        run("systemctl stop zino.socket")
        self.stop_server()
        self.stop_helper()
        self.look()
        self.wait_for_date()
        self.start_server()
        self.start_helper(GRANT)

    def wait_for_date(self):
        """An hourly timer runs in the next two hours. The clock skips them.

        systemd draws the delay of up to an hour again after each jump, so it goes for
        this step. The date stays that of Zino's file.
        """

        def runs():
            return output("systemctl show -P InvocationID zfs-scrub@tank.service")

        # Neither puts the clock right nor starts work of its own meanwhile.
        run("systemctl stop cron.service")
        output("timedatectl set-ntp false", check=False)
        if self.cli["scrub"] != "inactive":
            run("systemctl stop zfs-scrub@tank.service")
        prompt = Path(f"/run/systemd/system/{self.MONTHLY}.d/prompt.conf")
        prompt.parent.mkdir(parents=True)
        prompt.write_text("[Timer]\nRandomizedDelaySec=0\n")
        run("systemctl daemon-reload")
        before, skipped = runs(), 2 * 60 * 60
        time.clock_settime(time.CLOCK_REALTIME, time.time() + skipped)
        wait_until("the scrub at its date", lambda: runs() != before, tries=300)

        def scrubs():
            return "scrub in progress" in output("zpool status tank")

        wait_until("the scrub of the pool", scrubs, tries=300)
        self.cli["ran"] = True
        time.clock_settime(time.CLOCK_REALTIME, time.time() - skipped)
        shutil.rmtree(prompt.parent)
        run("systemctl daemon-reload")
        run("systemctl start cron.service")

    def finish(self):
        super().finish()
        run("umount /usr/sbin/zfs")
        run("umount /usr/bin/systemctl")


class Timers(Packaged):
    """Timers that Zino writes itself, and a helper that dies between two steps."""

    UNITS_OF_HOST = Path("/etc/systemd/system")
    WANTS = UNITS_OF_HOST / "timers.target.wants"
    GRANTED = "--schedules"

    def start(self):
        # The command that the file `hold` begins waits and then has no effect.
        wrap(
            "/usr/bin/systemctl",
            f"""\
if [[ -e {SLOW}/hold && "$*" == "$(<{SLOW}/hold)"* ]]; then
    touch {SLOW}/started
    until [[ -e {SLOW}/release ]]; do sleep 0.1; done
    exit 1
fi
""",
        )
        self.start_server()
        self.start_helper(self.GRANTED)

    def step_look(self):
        self.look()

    def hold(self, command):
        for name in ("started", "release"):
            (SLOW / name).unlink(missing_ok=True)
        (SLOW / "hold").write_text(command)

    def step_hold_reload(self):
        self.hold("daemon-reload")

    def step_hold_enable(self):
        self.hold("enable --now -- zino-")

    def step_kill(self):
        """Kill the helper while its command waits, which then has no effect."""
        wait_until("the held command", (SLOW / "started").exists, tries=200)
        before = self.helper.pid
        run("systemctl kill -s KILL --kill-whom=main zino-helper.service")
        (SLOW / "hold").unlink()
        (SLOW / "release").touch()

        # systemd starts it again after a wrong end.
        def ready():
            return self.helper.pid not in (0, before) and self.socket.is_socket()

        wait_until("the next helper", ready, tries=200)
        self.look()


class SelfTests(Timers):
    """Timers for the self-tests of disks, on a real systemd and an emulated SATA disk."""

    BY_ID = Path("/dev/disk/by-id")
    SATA = "ata-QEMU_HARDDISK_zino-ata"
    # Characters of real names, each of which systemd escapes in its own way.
    MANY = tuple(
        name.format(n)
        for n in range(6)
        for name in (
            "ata-WDC_WD80EFAX-68KNBN0_VAG{}:x",
            "nvme-eui.0025385b21404b9{}",
            "usb-A.B+C=D@E_1-0:{}",
            ".x--y{}",
        )
    )
    KINDS = ("short", "long")
    FILES = tuple(
        f"zino-selftest-{kind}@.{suffix}"
        for kind in KINDS
        for suffix in ("service", "timer")
    )

    @staticmethod
    def escaped(name):
        """What systemd makes of a name that `%I` has to give back."""
        escape = ["systemd-escape", "--", name]
        # Zino escapes no slash, because no name has one.
        return output(escape).strip()

    @classmethod
    def unit(cls, kind, name, suffix="timer"):
        return f"zino-selftest-{kind}@{cls.escaped(name)}.{suffix}"

    def prepare(self):
        super().prepare()
        run("usermod --append --groups sudo alice")
        run("zpool create -m none drives mirror /dev/sda /dev/nvme0n1")
        links = [self.unit(k, d) for d in (self.SATA, *self.MANY) for k in self.KINDS]
        self.OWN_FILES = {
            str(path)
            for path in (
                self.UNITS_OF_HOST,
                self.WANTS,
                *(self.UNITS_OF_HOST / file for file in self.FILES),
                *(self.WANTS / link for link in links),
                *(self.UNITS_OF_HOST / f"{link}.d" for link in links),
                *(self.UNITS_OF_HOST / f"{link}.d/zino.conf" for link in links),
            )
        }

    def look(self, names=(SATA,)):
        def ask(timer):
            shown = output(
                ["systemctl", "show", "-P", "UnitFileState", "-P", "ActiveState", timer]
            )
            return sorted(shown.split())

        def date(timer):
            shown = output(["systemctl", "show", "-P", "TimersCalendar", timer])
            return shown.partition("OnCalendar=")[2].partition(" ;")[0]

        listed = json.loads(output("systemctl list-timers --all --output=json"))
        failed = output("systemctl list-units --failed --plain --no-legend")
        prefix = "zino-selftest-"
        self.cli = {
            "on": [ask(self.unit(kind, name)) for name in names for kind in self.KINDS],
            "when": [date(self.unit(kind, n)) for n in names for kind in self.KINDS],
            # Zino's files with a time, by timer.
            "own": {
                path.parent.name.removesuffix(".d"): path.read_text()
                for path in self.UNITS_OF_HOST.glob(f"{prefix}*.timer.d/zino.conf")
            },
            "files": sorted(p.name for p in self.UNITS_OF_HOST.glob(f"{prefix}*@.*")),
            "links": sorted(p.name for p in self.WANTS.glob(f"{prefix}*")),
            "next": {t["unit"]: t["next"] for t in listed if prefix in t["unit"]},
            "failed": [line for line in failed.splitlines() if prefix in line],
        }

    def step_verify(self):
        """What systemd says about the unit files, and what a real start does."""
        files = [str(self.UNITS_OF_HOST / file) for file in self.FILES]
        service = self.unit("short", self.SATA, "service")
        verified = output(
            ["systemd-analyze", "verify", *files], False, subprocess.STDOUT
        )
        run(["systemctl", "start", service])
        security = output(["systemd-analyze", "security", "--no-pager", service])
        self.cli = {
            "verify": [line for line in verified.splitlines() if "zino-" in line],
            "security": security.splitlines()[-1],
            "result": output(["systemctl", "show", "-P", "Result", service]).strip(),
            "tests": self.tests(),
        }

    def tests(self):
        """The log of the disk itself."""
        disk = self.BY_ID / self.SATA
        log = json.loads(output(f"smartctl -j -l selftest {disk}", False))
        table = log["ata_smart_self_test_log"]["standard"].get("table", [])
        return [test["type"]["string"] for test in table]

    def step_hold_reset(self):
        self.hold("reset-failed -- zino-")

    def step_pull(self):
        """The disk is gone at its date."""
        disk = Path("/sys/block/sda")
        host = next(p for p in disk.resolve().parts if p.startswith("host"))
        self.scan = Path(f"/sys/class/scsi_host/{host}/scan")
        (disk / "device/delete").write_text("1")
        run("zpool scrub -w drives")

        def noticed():
            return output("zpool list -H -o health drives").strip() == "DEGRADED"

        wait_until("the missing disk", noticed, tries=200)
        service = self.unit("short", self.SATA, "service")
        subprocess.run(["systemctl", "start", service], check=False)
        self.look()

    def step_plug(self):
        self.scan.write_text("- - -")
        wait_until("the disk", (self.BY_ID / self.SATA).exists, tries=200)
        run("zpool online drives sda")

        def healthy():
            return output("zpool list -H -o health drives").strip() == "ONLINE"

        wait_until("the pool", healthy, tries=200)
        run("zpool wait -t resilver drives")
        run("udevadm settle")

    def step_by_hand(self):
        path = self.UNITS_OF_HOST / "zino-selftest-long@.service"
        self.saved = path.read_text()
        path.write_text(f"{self.saved}Nice=5\n")
        run("systemctl daemon-reload")

    def step_by_hand_gone(self):
        path = self.UNITS_OF_HOST / "zino-selftest-long@.service"
        path.write_text(self.saved)
        run("systemctl daemon-reload")

    def step_time_by_hand(self):
        """Someone adds a line to Zino's file with a time."""
        path = self.UNITS_OF_HOST / f"{self.unit('long', self.SATA)}.d/zino.conf"
        self.saved = path.read_text()
        path.write_text(f"{self.saved}RandomizedDelaySec=1h\n")
        run("systemctl daemon-reload")
        self.look()

    def step_time_by_hand_gone(self):
        path = self.UNITS_OF_HOST / f"{self.unit('long', self.SATA)}.d/zino.conf"
        path.write_text(self.saved)
        run("systemctl daemon-reload")

    def step_many(self):
        """24 disks that say they can test themselves, and whose tests always start."""
        report = {
            "smartctl": {"exit_status": 0},
            "smart_support": {"available": True, "enabled": True},
            "ata_smart_data": {"capabilities": {"self_tests_supported": True}},
        }
        wrap(
            "/usr/sbin/smartctl",
            f"""\
if [[ $(readlink -f -- "${{@: -1}}") == /dev/loop* ]]; then
    [[ $1 == -t ]] || echo '{json.dumps(report)}'
    exit 0
fi
""",
        )
        loops = []
        for index, name in enumerate(self.MANY):
            image = Path(f"/var/tmp/disk{index}")
            with image.open("wb") as file:
                file.truncate(80 << 20)
            loops.append(output(f"losetup --find --show {image}").strip())
            (self.BY_ID / name).symlink_to(loops[-1])
        run(["zpool", "create", "-m", "none", "many", *loops])
        self.look_many()

    def look_many(self):
        self.look(self.MANY)
        self.cli["expected"] = sorted(
            self.unit(kind, name) for name in self.MANY for kind in self.KINDS
        )

    def step_look_many(self):
        self.look_many()

    @property
    def one(self):
        return self.UNITS_OF_HOST / f"{self.unit('long', self.MANY[0])}.d"

    def step_refuse(self):
        """systemd enables the timer of one disk, but does not start it."""
        self.one.mkdir()
        (self.one / "lab.conf").write_text("[Unit]\nRefuseManualStart=yes\n")
        run("systemctl daemon-reload")

    def step_refuse_gone(self):
        shutil.rmtree(self.one)
        run("systemctl daemon-reload")

    def step_mask(self):
        run(["systemctl", "mask", "--", self.unit("long", self.MANY[0])])

    def step_unmask(self):
        run(["systemctl", "unmask", "--", self.unit("long", self.MANY[0])])

    def step_without_zino(self):
        """The date that only Zino's file has, the 20th at 05:00, comes without Zino."""
        run("systemctl stop zino.socket")
        self.stop_server()
        self.stop_helper()
        # systemd draws the delay again when the clock moves, so shorten it.
        timer = self.unit("long", self.SATA)
        directory = self.UNITS_OF_HOST / f"{timer}.d"
        (directory / "lab.conf").write_text("[Timer]\nRandomizedDelaySec=1s\n")
        run("systemctl daemon-reload")
        before = self.tests()
        run("timedatectl set-ntp false")
        now = output("date +%Y-%m-01").strip()
        date = output(
            f"date -d '{now} +1 month +19 days +5 hours -5 seconds' '+%F %T'"
        ).strip()
        run(["date", "-s", date])
        wait_until("the test", lambda: self.tests() != before, tries=300)
        self.look()
        self.cli["tests"] = self.tests()
        (directory / "lab.conf").unlink()
        run("systemctl daemon-reload")
        self.start_server()
        self.start_helper(GRANT)


class Snapshots(Timers):
    """Policies for snapshots that a real sanoid carries out, with and without Zino."""

    GRANTED = f"{GRANT} --schedules"
    SERVICE = "zino-snapshots.service"
    TIMER = "zino-snapshots.timer"
    SANOID = Path("/etc/sanoid")
    CONFIG = SANOID / "zino/sanoid.conf"
    DEFAULTS = Path("/usr/share/sanoid/sanoid.defaults.conf")
    FILES = (CONFIG, Timers.UNITS_OF_HOST / SERVICE, Timers.UNITS_OF_HOST / TIMER)
    OWN_FILES = frozenset(
        str(path)
        for path in (
            *FILES,
            # It gets the directory that Debian's package of sanoid lacks.
            "/etc",
            SANOID,
            CONFIG.parent,
            Timers.UNITS_OF_HOST,
            Timers.WANTS,
            Timers.WANTS / TIMER,
        )
    )
    # In days ago. Another program or a person gave the last three their names.
    OLD = (
        (40, "autosnap_held_daily"),
        (38, "autosnap_cloned_daily"),
        (36, "autosnap_plain_daily"),
        (34, "autosnap_young_daily"),
        (33, "before-upgrade"),
        (32, "backup_daily"),
        (31, "zfs-auto-snap_daily-2020-01-01-0000"),
    )

    def prepare(self):
        super().prepare()
        run("usermod --append --groups sudo alice")
        output("timedatectl set-ntp false", check=False)
        # The names hold the time in UTC, whatever the host uses.
        run("timedatectl set-timezone Asia/Kolkata")
        run(["zfs", "create", "tank/media/with space"])
        today = int(time.time()) // 86400 * 86400
        for days, name in self.OLD:
            time.clock_settime(time.CLOCK_REALTIME, today - days * 86400)
            run(f"zfs snapshot tank/media@{name}")
        run("zfs hold keep tank/media@autosnap_held_daily")
        run("zfs clone tank/media@autosnap_cloned_daily tank/clone")
        # Tomorrow, because files newer than the clock would look changed. The timer runs at :05
        # and :20, so nothing comes between two steps.
        time.clock_settime(time.CLOCK_REALTIME, today + 86400 + 12 * 3600 + 6 * 60)

    def start(self):
        wrap_zfs(f"""\
if [[ $1 == snapshot && -e {SLOW}/no-snapshots ]]; then
    echo "cannot create snapshots: out of space" >&2
    exit 1
fi
""")
        super().start()

    def finish(self):
        super().finish()
        run("umount /usr/sbin/zfs")
        run("umount /usr/bin/systemctl")

    def show(self, unit, key):
        return output(f"systemctl show -P {key} {unit}").strip()

    def look(self):
        listed = output(
            "zfs list -Hp -t snapshot -o name,creation -s creation -r tank"
        ).splitlines()
        failed = output("systemctl list-units --failed --plain --no-legend")
        journal = output(f"journalctl -u {self.SERVICE} -o cat --no-pager")
        self.cli = {
            "now": time.time(),
            "snapshots": {
                name: int(created)
                for name, created in (line.split("\t") for line in listed)
            },
            "on": [
                self.show(self.TIMER, key) for key in ("UnitFileState", "ActiveState")
            ],
            "result": self.show(self.SERVICE, "Result"),
            "files": [path.name for path in self.FILES if path.exists()],
            "directory": self.CONFIG.parent.exists(),
            "config": self.CONFIG.read_text() if self.CONFIG.exists() else "",
            "failed": [line for line in failed.splitlines() if "zino-" in line],
            "journal": journal.splitlines()[-60:],
        }

    def step_hold_disable(self):
        self.hold("disable --now -- zino-")

    def step_take(self):
        run(f"systemctl start {self.SERVICE}")
        self.look()

    def step_verify(self):
        """What systemd says about the unit files, and sanoid to an account without rights."""
        units = [str(self.UNITS_OF_HOST / unit) for unit in (self.SERVICE, self.TIMER)]
        said = output(["systemd-analyze", "verify", *units], False, subprocess.STDOUT)
        # `serve` works out the review by itself, because it could not ask sanoid.
        asked = subprocess.run(
            as_user(
                "zino",
                f"sanoid --configdir {self.CONFIG.parent} --readonly"
                " --cache-dir /tmp/sanoid --run-dir /tmp/sanoid --take-snapshots",
            ),
            capture_output=True,
            check=False,
            text=True,
        )
        self.cli = {
            "verify": [line for line in said.splitlines() if "zino-" in line],
            "unprivileged": [asked.returncode, (asked.stdout + asked.stderr)[-400:]],
        }

    def step_rename(self):
        run("zfs rename tank/media/photos tank/media/moved")
        self.step_take()

    def step_another(self):
        run("zfs create tank/media/photos")
        self.step_take()

    def step_break_defaults(self):
        """sanoid ends with an error without its own defaults."""
        self.DEFAULTS.rename(self.DEFAULTS.with_suffix(".gone"))

    def step_mend_defaults(self):
        self.DEFAULTS.with_suffix(".gone").rename(self.DEFAULTS)

    def skip(self, hours):
        """Move the clock to just before a date of the timer and wait for its run."""

        def runs():
            return self.show(self.SERVICE, "InvocationID")

        before = runs()
        hour = int(time.time()) // 3600 * 3600
        time.clock_settime(time.CLOCK_REALTIME, hour + hours * 3600 + 4 * 60 + 55)

        def ran():
            return runs() != before and (
                self.show(self.SERVICE, "ActiveState") == "inactive"
            )

        wait_until("the run at its date", ran, tries=1200)
        self.look()

    def step_without_zino(self):
        """The next hour comes without Zino, with a dataset that nobody told it about."""
        run("systemctl stop zino.socket")
        self.stop_server()
        self.stop_helper()
        run("zfs create tank/media/later")
        self.skip(1)
        self.start_server()
        self.start_helper(self.GRANTED)

    def step_fail_silently(self):
        """No snapshot works for two hours."""
        (SLOW / "no-snapshots").touch()
        self.skip(2)

    def step_mend(self):
        (SLOW / "no-snapshots").unlink()
        self.step_take()

    def step_by_hand(self):
        self.saved = self.CONFIG.read_text()
        self.CONFIG.write_text(self.saved.replace("frequently = 0", "frequently = 4"))

    def step_by_hand_gone(self):
        self.CONFIG.write_text(self.saved)


class Missing(Packaged):
    """A pool and a disk that are gone after a restart of the service, on real devices."""

    DISKS = ("vdc", "vdd")

    def prepare(self):
        super().prepare()
        run("usermod --append --groups sudo alice")
        run("zpool create -m none bay mirror /dev/vdc /dev/vdd")

    def restart(self, between=lambda: None):
        run("systemctl stop zino.socket")
        self.stop_server()
        between()
        self.start_server()

    def step_export(self):
        self.restart(lambda: run("zpool export bay"))

    def step_reguid(self):
        run("zpool import bay")
        before = output("zpool get -H -o value guid bay")
        run("zpool reguid bay")
        self.cli = {"changed": output("zpool get -H -o value guid bay") != before}

    def step_look(self):
        """A start of the service looks at the pools; their idle disks must not notice."""

        def requests():
            lines = Path("/proc/diskstats").read_text().splitlines()
            fields = [line.split() for line in lines]
            # Completed reads and writes.
            return {f[2]: [f[3], f[7]] for f in fields if f[2] in self.DISKS}

        run("zpool sync bay")
        # Longer than a transaction group stays open.
        time.sleep(12)
        before = requests()
        self.restart()
        time.sleep(3)
        self.cli = {"before": before, "after": requests()}

    def step_pull(self):
        """The disk leaves its bus, as if somebody pulled it."""
        slot = Path("/sys/block/vdd/device").resolve().parent
        (slot / "remove").write_text("1")
        output("zpool sync bay", check=False)

        def noticed():
            lines = output("zpool status bay").splitlines()
            return any("vdd" in line and "ONLINE" not in line for line in lines)

        wait_until("the missing disk", noticed, delay=0.5)
        self.restart()


class Support(Packaged):
    """`zino support` on a host that works, with a refused helper and without the ZFS module."""

    SETTINGS = Path("/etc/default/zino")
    # The scenario writes it, not Zino.
    OWN_FILES = (str(SETTINGS),)
    COMMAND = f"{ZINO} support"

    def prepare(self):
        super().prepare()
        run("zfs create tank/media/secret-plans")
        run("zfs snapshot tank/media/secret-plans@before-the-move")
        # The report reads the journal, where the package logs.
        helper = f"{ZINO} helper --user zino $HELPER_OPTIONS"
        unit = UNIT.format(command=helper, log="")
        self.change("zino-helper.service", unit.replace("append:", "journal"))

    def allow(self, options):
        super().allow(options)
        self.SETTINGS.write_text(self.OPTIONS.read_text())

    def only_report(self):
        self.local_commands(lambda: self.local("report", "zino", self.COMMAND))

    def step_healthy(self):
        def everybody():
            self.local("report", "root", f"runuser -u zino -- {self.COMMAND}")
            self.local("names", "zino", f"{self.COMMAND} --names --no-log")
            self.local("alice", "alice", self.COMMAND)
            self.local("root", "root", self.COMMAND)

        self.local_commands(everybody)

    def step_refused(self):
        self.stop_helper()
        self.allow("--datasets tank/media --share")
        run("systemctl start zino-helper.service")
        state = "systemctl show -P ActiveState zino-helper.service"
        wait_until("the refusal", lambda: "failed" in output(state), delay=0.2)
        self.only_report()

    def step_unloaded(self):
        run("systemctl stop zino.socket")
        self.stop_server()
        run("systemctl stop zfs-zed.service")
        run("zpool export tank")

        def unloaded():
            command = words("modprobe -r zfs")
            return subprocess.run(command, check=False).returncode == 0

        wait_until("the module to unload", unloaded, delay=0.2)
        # Otherwise the first `zfs` of any account loads it again.
        broken = Path("/etc/modprobe.d/broken.conf")
        broken.write_text("install zfs /bin/false\n")
        self.cli = {}
        self.local("report", "zino", self.COMMAND)
        broken.unlink()
        run("modprobe zfs")
        run("udevadm settle")
        run("zpool import -d /dev/mapper tank")
        run("systemctl start zfs-zed.service")
        self.start_server()


class Upgrade(Lab):
    """Pools with the features of OpenZFS 2.1, which all but one may get the others."""

    POOLS_OF_2_1 = ("old", "half", "boot", "plain")

    def prepare(self):
        for name in self.POOLS_OF_2_1:
            run(f"truncate -s 256M /var/tmp/{name}")
            run(
                "zpool create -m none -o compatibility=openzfs-2.1-linux"
                f" {name} /var/tmp/{name}"
            )
            run(f"zpool set compatibility=off {name}")
        run("zfs create boot/system")
        run("zpool set bootfs=boot/system boot")

    def start(self):
        # Like a `zpool` that ends after its first feature.
        wrap(
            "/usr/sbin/zpool",
            f"""\
if [[ "$*" == "upgrade half" ]]; then
    {SLOW}/zpool set feature@head_errlog=enabled half
    echo "cannot set property for 'half': out of space" >&2
    exit 1
fi
""",
        )
        self.start_server()
        self.start_helper(UPGRADES)

    def step_look(self):
        self.cli = {}
        for pool in self.POOLS_OF_2_1:
            text = output(f"zpool get -H -o property,value all {pool}")
            rows = (line.split("\t") for line in text.splitlines())
            self.cli[pool] = {
                name.removeprefix("feature@"): value
                for name, value in rows
                if name.startswith("feature@")
            }

    def step_enable(self):
        """Someone enables a feature in a shell after the review."""
        run("zpool set feature@block_cloning=enabled old")

    def step_again(self):
        self.cli = {}
        self.local("again", "root", "/usr/sbin/zpool upgrade old")


class Provider(Packaged):
    """The installed service with a provider of identities instead of Linux accounts."""

    HOST = Path("/etc/zino/config.toml")
    PEOPLE = Path("/var/lib/zino/people")
    WORK = Path("/run/provider")
    PORT = 8443
    # As the guide says.
    DROP_IN = """\
[Service]
LoadCredential=oidc:/etc/zino/oidc.secret
RestrictAddressFamilies=AF_INET AF_INET6
IPAddressDeny=
"""
    TEST = (
        "systemd-run --quiet --pipe --wait -p User=zino"
        f" -p LoadCredential=oidc:/etc/zino/oidc.secret {ZINO} auth test"
    )

    def prepare(self):
        super().prepare()
        run("usermod --append --groups sudo alice")
        self.WORK.mkdir(mode=0o700)
        subject = "-subj /CN=id.example -addext subjectAltName=DNS:id.example"
        run(
            f"openssl req -x509 -newkey rsa:2048 -nodes -days 2 {subject}"
            f" -keyout {self.WORK}/tls.key -out {self.WORK}/tls.crt",
            stderr=subprocess.DEVNULL,
        )
        # The host trusts the provider, so curl does too.
        shutil.copy(
            self.WORK / "tls.crt", "/usr/local/share/ca-certificates/zino-lab.crt"
        )
        run("update-ca-certificates", stdout=subprocess.DEVNULL)
        with Path("/etc/hosts").open("a") as hosts:
            hosts.write("127.0.0.1 id.example\n")
        # The report is withheld if this appears in a log.
        secret = (SEED / "key-input").read_text().split()[0]
        (self.WORK / "secret").write_text(secret)
        self.HOST.parent.mkdir()
        file = self.HOST.with_name("oidc.secret")
        file.touch(mode=0o600)
        file.write_text(f"{secret}\n")
        self.HOST.write_text(
            f"""\
[sign_in]
linux_accounts = false

[oidc.home]
name = "Home"
issuer = "https://id.example:{self.PORT}"
client_id = "zino"
client_secret = "credential:oidc"
administrators = ["admins"]
viewers = ["viewers"]
"""
        )
        directory = self.UNITS / "zino.service.d"
        (directory / "override.conf").write_text(self.DROP_IN)
        run("systemctl daemon-reload")
        self.provide()

    def provide(self):
        program = ["python3", SEED / "provider.py", self.WORK, str(self.PORT)]
        self.provider = subprocess.Popen(program)
        listens = f"ss -ltnH 'sport = :{self.PORT}'"
        wait_until("the provider", lambda: output(listens), delay=0.2)

    def finish(self):
        terminate(self.provider)
        super().finish()

    def ask(self, person, *arguments):
        """The status and the text of a page, with the cookies of this person."""
        jar, page = self.WORK / f"{person}.jar", self.WORK / "page"
        own = f"http://127.0.0.1:{self.port}"
        *options, path = arguments
        common = ("-L", "-b", str(jar), "-c", str(jar), "-H", f"Origin: {own}")
        status, _ = self.curl(*common, *options, own + path, into=str(page))
        return {"status": status, "page": page.read_text()}

    def sign_in(self, person, **claims):
        claims = {"sub": person, "preferred_username": person, **claims}
        (self.WORK / "person").write_text(json.dumps(claims))
        # curl does not follow the page that leads back, so this ends at the callback.
        back = self.ask(person, "/login/home")
        return {**self.ask(person, "/settings"), "back": back["status"]}

    def step_test(self):
        self.cli = {}
        self.local("test", "root", self.TEST)

    def step_people(self):
        self.cli = {
            "ada": self.sign_in("ada", groups=["admins"]),
            "alice": self.sign_in("alice", groups=["viewers"]),
            "eve": self.sign_in("eve", groups=["others"]),
            "bare": self.sign_in("bare"),
        }

    def step_settings(self):
        """`alice` at the provider chooses, while a Linux account `alice` has a home."""
        form = ("-d", "key=theme&value=nord&seen=", "/settings/change")
        saved = self.ask("alice", *form)
        files = []
        for path in self.PEOPLE.iterdir():
            facts = path.stat()
            files.append([path.owner(), f"{facts.st_mode & 0o777:o}", path.read_text()])
        self.cli = {
            "status": saved["status"],
            "page": saved["page"],
            "files": files,
            "directory": f"{self.PEOPLE.stat().st_mode & 0o777:o}",
            "home": Path("/home/alice/.config").exists(),
            "renamed": self.sign_in(
                "alice", preferred_username="bob", groups=["viewers"]
            ),
        }

    def step_outage(self):
        """The provider is gone, and Zino starts again without it."""
        terminate(self.provider)
        self.stop_server()
        self.start_server()
        self.cli = self.both_ways("late")

    def both_ways(self, person):
        password = (SEED / "password").read_text().strip()
        form = self.WORK / "form"
        form.write_text(f"user=alice&password={password}")
        return {
            "start": self.ask(person, "/login/home"),
            "linux": self.ask(person, "-d", f"@{form}", "/login"),
            "settings": self.ask(person, "/settings"),
        }

    def step_accounts(self):
        """Root lets Linux accounts in, as the guide says."""
        text = self.HOST.read_text()
        self.HOST.write_text(text.replace("accounts = false", "accounts = true"))
        run("systemctl restart zino")
        self.finish_trace(self.tracer)
        self.watch()
        self.cli = self.both_ways("alice-here")

    def step_recovered(self):
        """The provider answers again."""
        self.provide()
        # A failed look at a provider counts for five seconds.
        time.sleep(6)
        self.cli = self.sign_in("ada", groups=["admins"])


SCENARIOS = {
    "explorer": Explorer,
    "maintenance": Maintenance,
    "datasets": Datasets,
    "socket": Socket,
    "mountpoint": Mountpoint,
    "lifecycle": Lifecycle,
    "keys": Keys,
    "files": Files,
    "interruption": Interruption,
    "nfs": Nfs,
    "smb": Smb,
    "sign-in": SignIn,
    "service": Service,
    "settings": Settings,
    "provider": Provider,
    "module": Module,
    "schedules": Schedules,
    "self-tests": SelfTests,
    "snapshots": Snapshots,
    "missing": Missing,
    "support": Support,
    "upgrade": Upgrade,
}
