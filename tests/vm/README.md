# Debian 13 pool probe

From the repository root on x86_64 Linux with access to KVM, run as a regular user:

```sh
nix develop .#lab -c bash tests/vm/capture.sh
```

This is a lab command, not part of zfsui. It needs network access, four virtual CPUs and 4 GiB of guest RAM. The first run downloads Debian's [generic amd64 cloud image](https://cloud.debian.org/images/cloud/trixie/20261217-2695/) into the Nix store. The runner pins its SHA-512 digest. `generic` uses the regular Debian kernel rather than the cloud kernel.

Each run boots a fresh QCOW2 overlay. A NoCloud seed supplies [the guest script](guest.sh). The guest installs matching kernel headers, `zfs-dkms` and `zfsutils-linux` from Debian with `contrib` enabled. The repositories are live, not a package snapshot. If the headers disappear, review a newer image and its checksum together rather than building for another kernel.

Only the harness creates `tank` on a fresh 1 GiB virtual disk. It checks the guest and disk serials first. No host paths are shared with the guest, no ports are forwarded and there are no disk arguments. The guest sends results over virtio-serial. The runner removes the overlay, test disk and seed on exit. Never run `guest.sh` on the host.

## Observations for 0.0.1

The [fixtures](../fixtures/debian-13/openzfs-2.3.9/) come from kernel `6.12.122+deb13-amd64`. `/usr/sbin/zfs version` reported `zfs-2.3.9-0+deb13u1` and `zfs-kmod-2.3.9-0+deb13u1`. The reader was `nobody` (UID 65534, only group `nogroup`, GID 65534). `/dev/zfs` was `0666 root:root`. Neither query needed a privileged helper on this guest. That does not establish access on other hosts or for other commands.

Both `/usr/sbin/zpool` queries exited 0 with empty stderr in both states:

| Arguments                                          | Before pool creation              | After `zpool sync tank`                                             |
| -------------------------------------------------- | --------------------------------- | ------------------------------------------------------------------- |
| `list -jp -o name,guid,health,size,allocated,free` | Zero bytes on stdout              | `tank`, `ONLINE`, byte counts as decimal strings under `properties` |
| `status -j`                                        | JSON with an empty `pools` object | Same pool GUID and health, human-readable space values              |

`empty-list.stdout` is intentionally empty, not `{}`. Do not generalize this to failed commands, truncated output or arbitrary versions. Review the empty-list contract before implementing the adapter. The fixtures retain only disposable guest data. JSON is reformatted; generated GUIDs and allocations can change between runs.

To inspect a new capture, redirect the command's stdout to a local `report.json` outside the repository. Check `baseline`, `empty` and `healthy` for the argument vectors, exit codes and both output streams. A probe failure makes the runner exit nonzero after emitting the report. Extract the listing with `jq -j '.empty[0].stdout' report.json` (no extra newline) or `jq '.healthy[0].stdout | fromjson' report.json`. Index `1` holds status. Review the contents before replacing fixtures.
