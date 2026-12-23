#!/usr/bin/python3
"""Guest side of a browser scenario. cloud-init starts this file as root.

The rest of the guest code comes from the seed. Standard library only.
"""

import os
import subprocess
import sys
import traceback
from pathlib import Path

PORTS = "/dev/virtio-ports/org.zfsui."
SEED = Path("/root/seed")  # Out of reach for the test accounts.


def guard():
    """Never touch storage or accounts outside the disposable guest."""
    if Path("/sys/class/dmi/id/product_serial").read_text().strip() != "zfsui-lab":
        sys.exit("This is not the zfsui lab guest.")
    for port in ("progress", "report", "ready", "control"):
        if not Path(PORTS + port).is_char_device():
            sys.exit(f"Missing port {port}.")
    for disk, serial in (("vdb", "pool"), ("vdc", "mirror1"), ("vdd", "mirror2")):
        if Path(f"/sys/block/{disk}/serial").read_text().strip() != f"zfsui-{serial}":
            sys.exit(f"Unexpected disk {disk}.")


def main():
    SEED.mkdir(parents=True, exist_ok=True)
    device = "/dev/disk/by-label/cidata"
    subprocess.run(["mount", "-o", "ro", device, str(SEED)], check=True)
    sys.path.insert(0, str(SEED))
    sys.dont_write_bytecode = True
    from scenarios import SCENARIOS

    SCENARIOS[(SEED / "scenario").read_text()]().run()


if __name__ == "__main__":
    guard()
    try:
        progress = os.open(PORTS + "progress", os.O_WRONLY)
        os.dup2(progress, 1)
        os.dup2(progress, 2)
        sys.stdout.reconfigure(line_buffering=True)
        os.environ["LC_ALL"] = "C"
        main()
    finally:
        # Print a failure before the poweroff can close the progress port.
        if sys.exc_info()[0] not in (None, SystemExit):
            traceback.print_exc()
        subprocess.run(["systemctl", "--no-block", "poweroff"], check=False)
