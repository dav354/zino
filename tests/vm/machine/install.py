"""In the test machine: build the source in ~/next as a package and install it."""

import os
import shutil
import subprocess
import sys
import time
import tomllib
from pathlib import Path

HOME = Path.home()
TREE = HOME / "zino"
MACHINE = Path("/sys/class/dmi/id/product_serial")


def run(*command, **options):
    subprocess.run(command, cwd=TREE, check=True, **options)


if (
    subprocess.check_output(("sudo", "cat", MACHINE), text=True).strip()
    != "zino-machine"
):
    sys.exit("Only for the test machine.")

# A fresh tree without deleted files, but with what cargo has built already.
if (TREE / "target").exists():
    (TREE / "target").rename(HOME / "next/target")
shutil.rmtree(TREE, ignore_errors=True)
(HOME / "next").rename(TREE)

run("cargo", "build", "--quiet", "--locked", "--release", "--bin", "zino")

# debian/build.sh collects the licences with a part of Rust that Debian packs elsewhere.
licences = TREE / "target/licenses"
licences.mkdir(exist_ok=True)
for name in ("LICENSES-crates.txt", "LICENSES-rust.html"):
    (licences / name).write_text("Development build, see a release for the licences.\n")

manifest = tomllib.loads((TREE / "Cargo.toml").read_text())
release = manifest["workspace"]["package"]["version"].replace("-", "~")
version = f"{release}+dev{time.strftime('%Y%m%d%H%M%S', time.gmtime())}"
date = time.strftime("%a, %d %b %Y %H:%M:%S +0000", time.gmtime())
(TREE / "debian/changelog").write_text(
    f"zino ({version}) unstable; urgency=medium\n\n  * Development build.\n\n"
    f" -- zino-machine <root@localhost>  {date}\n"
)
for old in HOME.glob("zino_*"):
    old.unlink()
run("dpkg-buildpackage", "--build=binary", "--no-sign", stdout=subprocess.DEVNULL)
package = next(HOME.glob("zino_*.deb"))
apt = ("apt-get", "install", "-y", "-q", "--allow-downgrades")
keep = ("-o", "Dpkg::Options::=--force-confold")
environment = ("env", "DEBIAN_FRONTEND=noninteractive", "LC_ALL=C")
run("sudo", *environment, *apt, *keep, package, stdout=subprocess.DEVNULL)
units = ("zino.socket", "zino.service", "zino-helper.service")
run("systemctl", "is-active", "--quiet", *units, env=os.environ | {"LC_ALL": "C"})
print(f"Installed {version}.")
