"""In the test machine, as root: pools, people, shares and a year of snapshots, all invented.

Every password is the name of the account. `--grant` allows the installed helper everything.
"""

import random
import struct
import subprocess
import sys
import time
import zlib
from contextlib import contextmanager
from datetime import UTC, datetime, timedelta
from pathlib import Path

random.seed(20)
NOW = datetime.now(UTC).replace(microsecond=0)
DAY = timedelta(days=1)
MB = 1 << 20
GRANT = (
    "--datasets tank --datasets fast --datasets backup --datasets archive "
    "--restore --shares --smb-users --accounts --schedules --module-parameters"
)
LEGACY = Path("/srv/legacy-app")
PRIVATE_KEY = Path("/etc/zfs/keys/private.key")
# OpenZFS wants at least eight characters.
PASSPHRASE = "tank-vault"

# Name, number and groups. admin comes last and may use sudo.
PEOPLE = {
    "anna": (1101, "family,office,media"),
    "ben": (1102, "family,media"),
    "clara": (1103, "office"),
    "emil": (1104, "office"),
    "user": (1105, "zino-viewer"),
    "admin": (1201, "sudo,family,office,media"),
}

SAMBA = """
[scans]
   comment = Scanner drop, made by hand
   path = /tank/documents/scans
   valid users = @office
   read only = no
   force group = office

[iso]
   comment = Installation images, made by hand
   path = /fast/iso
   read only = yes
   guest ok = yes

# Shares of Zino
include = /etc/samba/zino.conf
"""
EXPORTS = """# Made by hand
/fast/iso 192.168.178.0/24(ro,no_subtree_check)
/tank/backups 192.168.178.0/24(rw,no_subtree_check)
"""
LOAD = """#!/bin/sh
# Keeps the charts moving. Overwrites its own files, so nothing grows.
set -e
n=$(($(date +%s) / 60 % 8))
dd if=/dev/urandom of=/fast/scratch/load-$n bs=128k count=2 conv=notrunc,fsync status=none
cat /fast/scratch/load-* >/dev/null
dd if=/dev/urandom of=/tank/backups/heartbeat bs=16k count=$((n + 1)) conv=notrunc,fsync status=none
cat /tank/media/music/*/*/*.flac >/dev/null
"""
UNITS = {
    "machine-key.service": """[Unit]
Description=Load the key of tank/private
DefaultDependencies=no
After=zfs-import.target
Before=zfs-mount.service
[Service]
Type=oneshot
ExecStart=/usr/sbin/zfs load-key tank/private
[Install]
WantedBy=zfs-mount.service
""",
    "machine-load.service": """[Unit]
Description=A little load for the charts
RequiresMountsFor=/fast/scratch /tank/backups
[Service]
Type=oneshot
ExecStart=/usr/local/sbin/machine-load
""",
    "machine-load.timer": """[Unit]
Description=A little load for the charts
[Timer]
OnCalendar=*:*:0/30
AccuracySec=1s
[Install]
WantedBy=timers.target
""",
    "machine-forward.service": """[Unit]
Description=Way from the forwarded port to Zino on loopback
[Service]
DynamicUser=yes
ExecStart=/usr/bin/socat TCP-LISTEN:18081,fork,reuseaddr TCP:127.0.0.1:18080
Restart=always
[Install]
WantedBy=multi-user.target
""",
}


def run(*args, data=None):
    text = data.encode() if isinstance(data, str) else data
    done = subprocess.run(args, input=text, capture_output=True, check=False)
    if done.returncode:
        raise SystemExit(f"{' '.join(map(str, args))}: {done.stderr.decode().strip()}")
    return done.stdout.decode()


def zfs(*args, **options):
    return run("zfs", *args, **options)


def disk(serial):
    found = [
        p for p in Path("/dev/disk/by-id").iterdir() if p.name.endswith(f"_{serial}")
    ]
    if not found:
        raise SystemExit(f"no disk with serial {serial}")
    return min(found)


def write(path, data, owner="anna", group="family", append=False):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    content = data.encode() if isinstance(data, str) else data
    with path.open("ab" if append else "wb") as file:
        file.write(content)
    run("chown", f"{owner}:{group}", path)


def noise(megabytes):
    return random.randbytes(megabytes * MB)


def picture(size, tint):
    """A real PNG, so that a preview shows something: a noisy gradient."""
    rows = bytearray()
    for y in range(size):
        rows.append(0)
        for x in range(size):
            grain = random.getrandbits(4)
            rows += bytes(
                ((x * 255 // size + grain) % 256, (y * 255 // size + grain) % 256, tint)
            )

    def part(kind, body):
        length = struct.pack(">I", len(body))
        return length + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    head = part(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0))
    pixels = part(b"IDAT", zlib.compress(bytes(rows), 1))
    return b"\x89PNG\r\n\x1a\n" + head + pixels + part(b"IEND", b"")


def scrub(pool):
    """The unit returns at once, so wait before the clock moves on."""
    unit = f"zfs-scrub@{pool}.service"
    run("systemctl", "start", unit)
    active = ("systemctl", "is-active", "--quiet", unit)
    while subprocess.run(active, check=False).returncode == 0:
        time.sleep(0.2)


def set_clock(moment):
    time.clock_settime(time.CLOCK_REALTIME, moment.timestamp())


@contextmanager
def moving_clock():
    """A year of history needs the clock. No timer may run meanwhile."""
    listing = run(
        "systemctl", "list-units", "--type=timer", "--no-legend", "--plain"
    ).splitlines()
    timers = [line.split()[0] for line in listing]
    run("systemctl", "stop", *timers, "cron.service")
    run("timedatectl", "set-ntp", "false")
    begin = time.monotonic()
    try:
        yield
    finally:
        set_clock(NOW + timedelta(seconds=time.monotonic() - begin))
        run("timedatectl", "set-ntp", "true")
        run("systemctl", "start", *timers)


def make_people():
    # The package creates this group later, with the same name.
    for group in ("family", "office", "media", "zino-viewer"):
        run("groupadd", "--force", "--system", group)
    for name, (number, groups) in PEOPLE.items():
        options = ("--create-home", "--shell", "/bin/bash", "--uid", str(number))
        run("useradd", *options, "--groups", groups, name)
    logins = "".join(f"{name}:{name}\n" for name in ("admin", "user"))
    run("chpasswd", data=logins)
    for name in ("anna", "ben", "clara"):
        run("smbpasswd", "-s", "-a", name, data=f"{name}\n" * 2)


def make_pools():
    names = ("-o", "ashift=12", "-o", "autotrim=on")
    for option in ("compression=lz4", "atime=off", "xattr=sa", "acltype=posix"):
        names += ("-O", option)

    def pool(name, *layout):
        run("zpool", "create", *names, name, *layout)

    disks = [disk(f"TANK-HDD-0{number}") for number in range(1, 7)]
    extra = [
        *("log", disk("TANK-LOG-01"), "cache", disk("TANK-CACHE-01")),
        *("spare", disk("TANK-SPARE-01")),
    ]
    pool("tank", "raidz2", *disks, *extra)
    pool("fast", "mirror", disk("FAST-NVME-01"), disk("FAST-NVME-02"))
    pool("backup", "mirror", disk("BACKUP-HDD-01"), disk("BACKUP-HDD-02"))
    pool("archive", disk("ARCHIVE-HDD-01"))


def make_datasets():
    def create(name, *options, data=None):
        flags = [part for option in options for part in ("-o", option)]
        zfs("create", *flags, name, data=data)

    create("tank/media", "recordsize=1M", "compression=off")
    for name in ("films", "music", "recordings"):
        create(f"tank/media/{name}")
    create("tank/photos", "recordsize=1M", "quota=1G")
    create("tank/documents", "compression=zstd", "reservation=128M")
    create("tank/documents/office")
    create("tank/documents/scans", "compression=gzip-9")
    create("tank/homes")
    for name, quota in (
        ("anna", "256M"),
        ("ben", "64M"),
        ("clara", "256M"),
        ("emil", "256M"),
    ):
        create(f"tank/homes/{name}", f"quota={quota}")
    create("tank/backups", "compression=zstd-9", "recordsize=1M")
    create("tank/timemachine", "recordsize=1M", "refquota=1G")
    create("tank/legacy-app", "mountpoint=legacy", "recordsize=16K")
    PRIVATE_KEY.parent.mkdir(mode=0o700, parents=True)
    PRIVATE_KEY.touch(mode=0o600)
    PRIVATE_KEY.write_bytes(random.SystemRandom().randbytes(32))
    location = f"keylocation=file://{PRIVATE_KEY}"
    create("tank/private", "encryption=aes-256-gcm", "keyformat=raw", location)
    vault = f"{PASSPHRASE}\n" * 2
    create("tank/vault", "encryption=on", "keyformat=passphrase", data=vault)
    create("tank/vm", "mountpoint=none")
    zfs("create", "-s", "-V", "2G", "-o", "volblocksize=16K", "tank/vm/mailserver")
    create("fast/databases", "recordsize=16K", "logbias=throughput")
    create("fast/databases/shop", "recordsize=8K")
    create("fast/scratch", "sync=disabled", "quota=64M", "primarycache=metadata")
    create("fast/iso", "recordsize=1M")
    zfs("create", "-V", "256M", "-o", "volblocksize=16K", "fast/cloud-disk")
    create("backup/nas")
    create("archive/2019-2024", "compression=zstd-19")
    LEGACY.mkdir(parents=True)
    run("mount", "-t", "zfs", "tank/legacy-app", LEGACY)


def fill():
    for film in ("Harbour Lights (2011)", "Seven Winters (2020)", "Paper Boats (2023)"):
        path = f"/tank/media/films/{film}/{film}.mkv"
        write(path, noise(9), "anna", "media")
    songs = ("Morning Tram", "Salt and Cedar", "Night Ferry", "Low Tide")
    for number, song in enumerate(songs, 1):
        path = f"/tank/media/music/The Invented Band/Coastlines/{number:02} {song}.flac"
        write(path, noise(2), "ben", "media")
    write("/fast/iso/debian-installer-invented.iso", noise(16), "root", "root")
    for year in (2019, 2021, 2023, 2024):
        rows = "".join(
            f"{year}-{month:02}-{day:02};invoice;{random.randint(5, 900)}.00\n"
            for month in range(1, 13)
            for day in range(1, 29)
        )
        folder = "/archive/2019-2024"
        write(f"{folder}/bookkeeping-{year}.csv", rows * 20, "clara", "office")
        write(f"{folder}/photos-{year}.tar", noise(6), "clara", "office")
    write("/tank/homes/ben/Downloads/game-assets.zip", noise(54), "ben", "ben")
    write("/tank/homes/clara/todo.txt", "call the printer\n", "clara", "clara")
    write("/tank/homes/emil/cv.txt", "Invented person\n", "emil", "emil")
    write("/tank/private/insurance.txt", "Policy number: invented\n")
    write("/tank/vault/recovery-codes.txt", "Invented: 0000 1111 2222\n")
    write(LEGACY / "app.db", noise(3), "root", "root")
    write("/fast/databases/shop/orders.ibd", noise(8), "root", "root")
    for number in range(4):
        path = f"/tank/timemachine/anna-laptop.sparsebundle/bands/{number:x}"
        write(path, noise(8), "anna", "anna")
    prices = "".join(f"part {number};{number * 3}.50\n" for number in range(1, 60))
    path = "/tank/documents/office/price-list.csv"
    write(path, f"article;price\n{prices}", "clara", "office")
    for name in ("anna", "ben", "clara", "emil"):
        run("chown", f"{name}:{name}", f"/tank/homes/{name}")
        Path(f"/tank/homes/{name}").chmod(0o700)


def change_files(count, moment, kind):
    day = moment.strftime("%Y-%m-%d %H:%M")
    documents = Path("/tank/documents")
    event = random.choice(("offer sent", "invoice paid", "visit on site"))
    line = f"{day}  {event}\n"
    write(documents / "office/worklog.txt", line, "clara", "office", append=True)
    weather = random.choice(("Rain.", "Sun.", "Fog on the river."))
    entry = f"\n## {day}\n\n{weather}\n"
    write("/tank/homes/anna/notes/diary.md", entry, "anna", "anna", append=True)
    if kind != "hourly":
        row = f"{moment:%Y-%m-%d};{random.randint(1200, 2700)}\n"
        write(documents / "household-budget.csv", row, append=True)
        image = picture(150, count * 2 % 256)
        write(f"/tank/photos/{moment:%Y/%m}/IMG_{count:04}.png", image, "ben")
    if count % 5 == 0:
        letter = f"Letter of {day}\n" + "Lorem ipsum, invented. " * 200
        write(documents / f"scans/letter-{count:03}.txt", letter, "clara", "office")
    if count % 9 == 0:
        (documents / f"scans/letter-{count - 4:03}.txt").unlink(missing_ok=True)
    if count % 20 == 0:
        dump = f"-- dump {day}\n" + "INSERT INTO orders VALUES (1);\n" * 4000
        write(f"/tank/backups/shop-{moment:%Y%m%d}.sql", dump, "root", "root")


def copy_to_backup():
    """A copy with received properties."""
    zfs("snapshot", "-r", "tank/documents@offsite")
    send = ("zfs", "send", "-R", "tank/documents@offsite")
    target = ("-u", "-o", "readonly=on", "backup/nas/documents")
    with subprocess.Popen(send, stdout=subprocess.PIPE) as source:
        subprocess.run(("zfs", "receive", *target), stdin=source.stdout, check=True)
    if source.returncode:
        raise SystemExit("zfs send failed")


def one_time_events(count, name):
    if count in (10, 30, 48, 74):
        scrub("tank")
        scrub("fast")
    if count == 12:
        zfs("snapshot", "-r", "tank/documents@before-tax-return")
        zfs("hold", "-r", "tax-return", "tank/documents@before-tax-return")
        bookmark = "tank/documents#tax-return"
        zfs("bookmark", "tank/documents@before-tax-return", bookmark)
    if count == 40:
        zfs("snapshot", "tank/media/films@keep-forever")
        zfs("hold", "do-not-delete", "tank/media/films@keep-forever")
        films = Path("/tank/media/films")
        (films / "Seven Winters (2020)").rename(films / "Seven Winters - Cut (2020)")
        (films / "Paper Boats (2023)/Paper Boats (2023).mkv").unlink()
    if count == 60:
        zfs("snapshot", "tank/legacy-app@before-update")
        write(LEGACY / "app.db", noise(3), "root", "root")
    if count == 74:
        copy_to_backup()
    if count == 75:
        zfs("clone", f"tank/documents/office@{name}", "tank/documents-test")


def live_a_year():
    """Weekly steps for a year, daily ones for a month, hourly ones for two days."""
    steps = [(NOW - week * 7 * DAY, "weekly") for week in range(52, 4, -1)]
    steps += [(NOW - day * DAY, "daily") for day in range(29, 2, -1)]
    steps += [(NOW - timedelta(hours=hour), "hourly") for hour in range(47, 0, -1)]
    for count, (moment, kind) in enumerate(steps):
        set_clock(moment)
        change_files(count, moment, kind)
        name = moment.strftime("auto-%Y-%m-%d-%H%M")
        tank = ["documents", "documents/office", "documents/scans", "homes/anna"]
        if kind != "hourly":
            tank += ["photos", "homes/clara"]
            zfs("snapshot", f"fast/databases/shop@{name}")
        if kind == "weekly" and count % 4 == 0:
            tank += ["media/films", "vm/mailserver", "private"]
        zfs("snapshot", *(f"tank/{dataset}@{name}" for dataset in tank))
        one_time_events(count, name)
    set_clock(NOW - timedelta(minutes=20))
    for pool in ("fast", "backup", "tank"):
        scrub(pool)
    run("zpool", "offline", "backup", disk("BACKUP-HDD-02"))
    zfs("unmount", "tank/vault")
    zfs("unload-key", "tank/vault")


def set_permissions():
    for group, mode, *names in (
        ("media", "2775", "media", "media/films", "media/music", "media/recordings"),
        ("family", "2770", "photos", "documents"),
        ("office", "2770", "documents/office", "documents/scans"),
    ):
        paths = [f"/tank/{name}" for name in names]
        run("chown", f"root:{group}", *paths)
        run("chmod", mode, *paths)
    scans = "u:clara:rwX,g:office:rX,d:u:clara:rwX,d:g:office:rX"
    run("setfacl", "-R", "-m", scans, "/tank/documents/scans")
    run("setfacl", "-m", "u:ben:r-x,d:u:ben:r-x", "/tank/documents/office")
    run("setfacl", "-m", "g:office:x", "/tank/documents")
    run("chown", "anna:anna", "/tank/timemachine")


def append(path, text):
    with Path(path).open("a") as file:
        file.write(text)


def start_services():
    append(
        "/etc/fstab",
        f"tank/legacy-app {LEGACY} zfs nofail,x-systemd.requires=zfs-import.target 0 0\n",
    )
    append("/etc/samba/smb.conf", SAMBA)
    append("/etc/exports", EXPORTS)
    zfs("set", "sharenfs=ro=@192.168.178.0/24", "tank/media/recordings")
    load = Path("/usr/local/sbin/machine-load")
    load.write_text(LOAD)
    load.chmod(0o755)
    for name, text in UNITS.items():
        Path("/etc/systemd/system", name).write_text(text)
    drop_in = Path("/etc/systemd/system/zino.socket.d/machine.conf")
    drop_in.parent.mkdir()
    drop_in.write_text("[Socket]\nListenStream=\nListenStream=127.0.0.1:18080\n")
    run("systemctl", "daemon-reload")
    storage = ("zfs-import-cache", "zfs-mount", "zfs-share", "zfs-zed")
    shares = ("smbd", "nmbd", "nfs-server", "avahi-daemon")
    run("systemctl", "enable", "zfs-import.target", "zfs.target", *storage)
    run("systemctl", "enable", "machine-key.service")
    run("systemctl", "enable", "--now", "cron", *shares)
    run("systemctl", "restart", *shares, "zfs-zed")
    run("systemctl", "enable", "--now", "machine-load.timer", "machine-forward")


def grant():
    settings = Path("/etc/default/zino")
    lines = settings.read_text().splitlines()
    if sum(line.startswith("HELPER_OPTIONS=") for line in lines) != 1:
        raise SystemExit(f"{settings} does not name the options of the helper once")
    changed = [
        f"HELPER_OPTIONS={GRANT}" if line.startswith("HELPER_OPTIONS=") else line
        for line in lines
    ]
    settings.write_text("\n".join(changed) + "\n")
    run("systemctl", "restart", "zino-helper")
    # Time for a wrong option to show.
    time.sleep(2)
    run("systemctl", "is-active", "--quiet", "zino-helper")


def main():
    if Path("/sys/class/dmi/id/product_serial").read_text().strip() != "zino-machine":
        sys.exit("Only for the test machine.")
    if sys.argv[1:] == ["--grant"]:
        grant()
        return
    run("cloud-init", "status", "--wait")
    # Later boots have no seed.
    Path("/etc/cloud/cloud-init.disabled").touch()
    run("apt-get", "update", "-q")
    tools = ("build-essential", "debhelper")
    run("apt-get", "install", "-y", "-q", "--no-install-recommends", *tools)
    run("systemctl", "unmask", "zfs-load-module.service")
    Path("/etc/modules-load.d/zfs.conf").write_text("zfs\n")
    Path("/etc/modprobe.d/zfs.conf").write_text("options zfs zfs_arc_max=1073741824\n")
    run("modprobe", "zfs")
    make_people()
    with moving_clock():
        set_clock(NOW - 366 * DAY)
        make_pools()
        make_datasets()
        fill()
        live_a_year()
    set_permissions()
    start_services()


if __name__ == "__main__":
    main()
