# Debian 13 guest probes

From the repository root on x86_64 Linux with access to KVM, run as a regular user:

```sh
nix develop .#lab -c bash tests/vm/capture.sh      # OpenZFS pool queries
nix develop .#lab -c bash tests/vm/capture.sh pam  # unprivileged PAM checks
```

This is a lab command, not part of zfsui. It needs network access, four virtual CPUs and 4 GiB of guest RAM. The first run downloads Debian's [generic amd64 cloud image](https://cloud.debian.org/images/cloud/trixie/20261217-2695/) into the Nix store. The runner pins its SHA-512 digest. `generic` uses the regular Debian kernel rather than the cloud kernel.

Each run boots a fresh QCOW2 overlay. A NoCloud seed supplies the scenario's guest script. [The ZFS guest](zfs-guest.sh) installs matching kernel headers, `zfs-dkms` and `zfsutils-linux` from Debian with `contrib` enabled. The repositories are live, not a package snapshot. If the headers disappear, review a newer image and its checksum together rather than building for another kernel.

Only the harness creates `tank` on a fresh 1 GiB virtual disk. It checks the guest and disk serials first. No host paths are shared with the guest, no ports are forwarded and there are no disk arguments. The guest sends results over virtio-serial. The runner removes the overlay, test disk and seed on exit. [The PAM guest](pam-guest.sh) installs `pamtester` and Debian's Rust toolchain and creates test accounts with random passwords that never leave the guest. Never run a guest script on the host.

## Observations for 0.0.1

The [fixtures](../fixtures/debian-13/openzfs-2.3.9/) come from kernel `6.12.122+deb13-amd64`. `/usr/sbin/zfs version` reported `zfs-2.3.9-0+deb13u1` and `zfs-kmod-2.3.9-0+deb13u1`. The reader was `nobody` (UID 65534, only group `nogroup`, GID 65534). `/dev/zfs` was `0666 root:root`. Neither query needed a privileged helper on this guest. That does not establish access on other hosts or for other commands.

Both `/usr/sbin/zpool` queries exited 0 with empty stderr in both states:

| Arguments                                          | Before pool creation              | After `zpool sync tank`                                             |
| -------------------------------------------------- | --------------------------------- | ------------------------------------------------------------------- |
| `list -jp -o name,guid,health,size,allocated,free` | Zero bytes on stdout              | `tank`, `ONLINE`, byte counts as decimal strings under `properties` |
| `status -j`                                        | JSON with an empty `pools` object | Same pool GUID and health, human-readable space values              |

`empty-list.stdout` is intentionally empty, not `{}`. Do not generalize this to failed commands, truncated output or arbitrary versions. Review the empty-list contract before implementing the adapter. The fixtures retain only disposable guest data. JSON is reformatted; generated GUIDs and allocations can change between runs.

To inspect a new capture, redirect the command's stdout to a local `report.json` outside the repository. Check `baseline`, `empty` and `healthy` for the argument vectors, exit codes and both output streams. A probe failure makes the runner exit nonzero after emitting the report. Extract the listing with `jq -j '.empty[0].stdout' report.json` (no extra newline) or `jq '.healthy[0].stdout | fromjson' report.json`. Index `1` holds status. Review the contents before replacing fixtures.

## PAM as an unprivileged caller

With `libpam-modules` 1.7.0-5 each probe ran `pamtester` as the named caller, never as root. `/usr/sbin/unix_chkpwd` was `-rwxr-sr-x root shadow`. `login` and `other` gave identical results:

| Caller and target                     | `authenticate` then `acct_mgmt`                                 |
| ------------------------------------- | --------------------------------------------------------------- |
| Own account, correct password         | Both succeed                                                    |
| Own account, wrong password           | Denied                                                          |
| Another account, its correct password | Denied: an unprivileged process can verify only its own account |
| Locked own account                    | Denied                                                          |
| Expired own account                   | Denied, reported as expired                                     |
| Own account requiring a new password  | `acct_mgmt` returns “new authentication token required”         |

No test password appeared in the journal. Both stacks reach `pam_unix.so nullok` through `common-auth`, so an account with an empty password would pass `authenticate`; this was not exercised. `common-account` returns early for `new_authtok_reqd`, so a caller must accept only `PAM_SUCCESS`. `login` adds `pam_nologin` and a three-second failure delay; `other` contains only the `common-*` includes. These results describe this image, not other PAM stacks.

### The in-tree binding

The runner copies the Git-tracked working tree and vendored crates into the seed. The guest builds the [`pam-check` example](../../crates/zfsui/examples/pam-check.rs) offline with Debian's `rustc` 1.85.1, without Nix, then runs it as each account. It uses the [foreground login policy](../../docs/decisions/0013-foreground-login.md): the invoking account and the `login` service.

| Caller and input                          | Output         |
| ----------------------------------------- | -------------- |
| `alice`, correct password                 | `ok`           |
| `alice`, wrong password                   | `Denied(7)`    |
| `alice`, empty password                   | `Rejected`     |
| Locked or expired account, its password   | `Denied(7)`    |
| Account requiring a new password          | `Denied(12)`   |
| `alice`, correct password, `/etc/nologin` | `Denied(7)`    |
| `root`                                    | `account:Root` |

The runner fails if an output does not start with the expected value or if a test password appears in the journal or the report. Logout, session expiry and an unavailable PAM stack need the web layer and remain untested.
