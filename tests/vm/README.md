# Debian 13 guest probes

From the repository root on x86_64 Linux with access to KVM, run as a regular user:

```sh
nix develop .#lab -c bash tests/vm/capture.sh      # OpenZFS pool and dataset queries
nix develop .#lab -c bash tests/vm/capture.sh pam  # unprivileged PAM checks
nix develop .#lab -c bash tests/vm/capture.sh e2e  # zfsui serve against Playwright
```

This is a lab command, not part of zfsui. It needs network access, four virtual CPUs and 4 GiB of guest RAM. The first run downloads Debian's [generic amd64 cloud image](https://cloud.debian.org/images/cloud/trixie/20261217-2695/) into the Nix store. The runner pins its SHA-512 digest. `generic` uses the regular Debian kernel rather than the cloud kernel.

Each run boots a fresh QCOW2 overlay. A NoCloud seed supplies the scenario's guest script. [The ZFS guest](zfs-guest.sh) installs matching kernel headers, `zfs-dkms` and `zfsutils-linux` from Debian with `contrib` enabled. The repositories are live, not a package snapshot. If the headers disappear, review a newer image and its checksum together rather than building for another kernel.

Only the harness creates pools. It checks the guest and disk serials first. `tank` uses a fresh 1 GiB virtual disk. The `zfs` scenario adds two more for the `archive` mirror. No host paths are shared with the guest and there are no disk arguments. Only `e2e` forwards a port, from host `127.0.0.1:18080` into the guest. The guest sends results over virtio-serial. The runner removes the overlay, test disks and seed on exit. [The PAM guest](pam-guest.sh) installs `pamtester` and `rustc-web` and creates test accounts with random passwords that never leave the guest. Never run a guest script on the host.

## Observations for 0.0.1

The [fixtures](../fixtures/debian-13/openzfs-2.3.9/) come from kernel `6.12.122+deb13-amd64`. `/usr/sbin/zfs version` reported `zfs-2.3.9-0+deb13u1` and `zfs-kmod-2.3.9-0+deb13u1`. The reader was `nobody` (UID 65534, only group `nogroup`, GID 65534). `/dev/zfs` was `0666 root:root`. Neither query needed a privileged helper on this guest. That does not establish access on other hosts or for other commands.

Both `/usr/sbin/zpool` queries exited 0 with empty stderr in both states:

| Arguments                                          | Before pool creation              | After `zpool sync tank`                                             |
| -------------------------------------------------- | --------------------------------- | ------------------------------------------------------------------- |
| `list -jp -o name,guid,health,size,allocated,free` | Zero bytes on stdout              | `tank`, `ONLINE`, byte counts as decimal strings under `properties` |
| `status -j`                                        | JSON with an empty `pools` object | Same pool GUID and health, human-readable space values              |

`empty-list.stdout` is intentionally empty, not `{}`. Do not generalize this to failed commands, truncated output or arbitrary versions. [ADR 0012](../../docs/decisions/0012-pool-summary-parser.md) requires status to confirm an empty pool list. The fixtures retain only disposable guest data. JSON is reformatted; generated GUIDs and allocations can change between runs.

To inspect a new capture, redirect the command's stdout to a local `report.json` outside the repository. Check `baseline`, `empty`, `healthy`, `inventory` and `denied` for the argument vectors, exit codes and both output streams. Unexpected probe results make the runner exit nonzero after emitting the report. Extract the listing with `jq -j '.empty[0].stdout' report.json` (no extra newline) or `jq '.healthy[0].stdout | fromjson' report.json`. Index `1` holds status. Review the contents before replacing fixtures.

## Inventory probes for 0.1

On the same Debian and OpenZFS versions, `nobody` could read all five queries with `/dev/zfs` at `0666`. The [guest script](zfs-guest.sh) runs them with a cleared environment, `LC_ALL=C` and a fixed `PATH`. The `empty`, `inventory` and `denied` arrays use this order:

| Index | Query                                      | Evidence in `inventory`                                                                                                                                                         |
| ----- | ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 0     | `zpool list -jp` with the columns above    | `tank` is `ONLINE`, `archive` is `DEGRADED`. Both report exact byte counts.                                                                                                     |
| 1     | `zpool status -j`                          | The `archive` mirror has one `ONLINE` and one `FAULTED` member after the harness forces a fault on the second virtual disk.                                                     |
| 2     | `zpool get -j all`                         | `feature@lz4_compress` is `active` on `tank` and `disabled` on `archive` (`compatibility=legacy`). `feature@large_blocks` is `enabled` on `tank`.                               |
| 3     | `zfs list -jp` for filesystems and volumes | `tank/media` is mounted, `tank/media/photos` is not. `tank/volume` is a 32 MiB zvol with `-` for mount state.                                                                   |
| 4     | `zfs get -jp` for the same types           | `tank/media` inherits `lz4` from `tank` and has a local 128 MiB quota. `tank/locked` reports `keystatus=unavailable` after the guest discards its temporary key and unloads it. |

Before pool creation, `zfs list` returned exit 0, an empty `datasets` object and `no datasets available` on stderr. Both `get` queries returned empty objects with no diagnostic. After the guest restricted `/dev/zfs` to `0600`, all five queries exited 1 with empty stdout and a permission error. The harness never retries as root. This version supports all five JSON queries, so the run provides no example of an unsupported JSON option.

[The fixture check](../fixtures/inventory.jq) compares pool and dataset GUIDs across commands and verifies the scenarios above in both live captures and saved fixtures. [probes.json](../fixtures/debian-13/openzfs-2.3.9/probes.json) preserves `kernel`, `baseline`, `empty` and `denied`, including the exact arguments and diagnostics. The five `inventory-*.json` files are decoded stdout in query order (`list`, `status`, `features`, `datasets`, `properties`). For `features`, keep only `guid`, `readonly`, `compatibility`, `feature@lz4_compress`, `feature@large_blocks` and `feature@encryption` under each pool's `properties`. Keep all five files from the same run. The older `healthy` fixtures have independent GUIDs.

### Synthetic failures

Run `bash tests/fixtures/check.sh` without a VM. After validating the guest fixtures, [the negative tests](../fixtures/synthetic/check.jq) change one response at a time in memory and check the reason for rejection. They pair a valid `zpool status` with a [synthetic rejection of `zfs get -j`](../fixtures/synthetic/unsupported-get.json), omit the module version, truncate JSON, change the output version and corrupt feature, mount, source and identity fields. The simulated diagnostic is not evidence of how another OpenZFS version reports an unsupported option. These checks test the fixtures, not the explorer's handling of partial results.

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

The runner copies the Git-tracked working tree and vendored crates into the seed. The guest builds the [`pam-check` example](../../crates/zfsui/examples/pam-check.rs) offline with Debian's `rustc-web` (Rust 1.96.0 in the latest run), without Nix, then runs it as each account. It uses the [foreground login policy](../../docs/decisions/0013-foreground-login.md): the invoking account and the `login` service.

| Caller and input                          | Output         |
| ----------------------------------------- | -------------- |
| `alice`, correct password                 | `ok`           |
| `alice`, wrong password                   | `Denied(7)`    |
| `alice`, empty password                   | `Rejected`     |
| Locked or expired account, its password   | `Denied(7)`    |
| Account requiring a new password          | `Denied(12)`   |
| `alice`, correct password, `/etc/nologin` | `Denied(7)`    |
| `root`                                    | `account:Root` |

The runner checks each output against the expected prefix. Before forwarding a report, the guest checks the journal, probe results and router diagnostics for every generated password. A match aborts the run.

### HTTP access with real PAM

The same `capture.sh pam` run builds [`access-check`](../../crates/zfsui/examples/access-check.rs). It sends requests through the real Axum router in the guest without opening a network port. Any attempt to query storage fails the test. The `access` array records seven successful checks:

- Locked, expired and password-change-required accounts each received HTTP 401 and no session cookie.
- A private mount namespace gave one process a `login` stack with `pam_debug.so auth=authinfo_unavail`. It received HTTP 503 and no session cookie. The next login used the original stack.
- Three successful logins as `alice` tested idle expiry, absolute expiry and logout. Each replay of the original cookie received HTTP 401 from `GET /api/v1/pools`.

The expiry cases set one timeout to zero in the test app. They exercise rejection immediately after login, not a wall-clock wait. The [session tests](../../crates/zfsui/src/session.rs) cover activity and time boundaries. The production server exposes no timeout override.

## Local demo without a guest

Run as an unprivileged user from the repository root:

```sh
nix develop .#lab -c cargo build --locked
nix develop .#lab -c playwright test --config tests/e2e/playwright.config.js
```

Without a guest reference, Playwright starts `zfsui demo` on `127.0.0.1:18082` and stops it after the [browser test](../e2e/demo.spec.js). The test checks the demo marker on the dashboard, pool and dataset pages, synthetic pool values, the absence of forms and session cookies, rejected writes and attempts to select live data. The [router tests](../../crates/zfsui/tests/web.rs) also exercise the reverse case: requesting demo data from `serve` cannot bypass login.

A local `strace` of the demo on x86_64 Linux during page and API reads and rejected login, logout and write attempts showed only the server executable, a loopback bind and no outgoing connections or file writes. It did not open `/dev/zfs`, account files or PAM configuration. The binary still links the PAM library for `serve`.

## The explorer end to end

`capture.sh e2e` boots [the e2e guest](e2e-guest.sh) with three virtual disks. It installs OpenZFS, creates `tank` and an account `alice` with a random password shared only with Playwright. It builds `zfsui` offline with `rustc-web` and starts `zfsui serve --read-only --port 18080` as `alice`. `socat` stands in for an SSH tunnel: QEMU forwards host `127.0.0.1:18080` to it, and it connects to zfsui's loopback listener. The guest then reads `zpool list -jp` as root, independently of zfsui, and hands that reading to the host.

[Playwright](../e2e/explorer.spec.js) runs Chromium on the host. It checks that anonymous visitors get only the sign-in form and a 401 from the API, that a wrong password creates no session, and that the table, its exact byte counts, the binary units and the API all match the root reading. Signed in, it reads `GET /api/v1/inventory` as `alice` and checks that every section has data and that pool and dataset GUIDs match across sections. It follows the tree to the pool page and the root dataset and compares the VDEV states, GUID and mount state with that response. It also checks that the only form is sign-out, that write requests return 404 or 405, that a cross-origin post is refused and that sign-out ends the session.

Playwright then changes the guest through fixed harness steps. It writes a step name to the `control` FIFO, the guest runs the matching commands as root and replies with root readings from the same queries zfsui uses. Any other name ends the loop. The steps run in this order:

| Step        | Harness action                                                                                        | Browser and API check                                                                                          |
| ----------- | ----------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `inventory` | Nested filesystems, a zvol, a local quota and `archive`, a legacy mirror with one forced-faulted disk | Pool rows, exact byte counts, member states, dataset types, GUIDs, mount state and property sources match root |
| `change`    | `zfs set compression=zstd tank/media`                                                                 | After Refresh, the value is `zstd` with source Local instead of inherited                                      |
| `remove`    | `zfs destroy tank/media/photos` while it is open                                                      | Refresh returns 404 with an explanation, no dataset details and no selected tree entry                         |
| `deny`      | `chmod 0600 /dev/zfs`                                                                                 | The dashboard keeps both pools marked stale with their time, the API returns 502 with `stale` data             |
| `allow`     | `chmod 0666 /dev/zfs`                                                                                 | The next refresh is current again                                                                              |
| `empty`     | `zpool export -a`                                                                                     | The dashboard shows no pools and no error, the API returns empty data                                          |

Only zfsui runs between two steps. Before each step and after the server stops, the guest compares `zpool history`, pool properties other than space accounting and locally set dataset properties with the state recorded after the previous step. It also lists files changed under `/etc`, `/home/alice` and `/usr/local` since then. Harness steps may change storage and `/etc/zfs/zpool.cache`; zfsui may not. The guest finally stops zfsui with SIGTERM and searches its log for the password. The runner fails unless Playwright passes, all six steps ran, zfsui was still running and exited with 0, nothing changed between steps and no password was logged.

A failure of a single query cannot be induced on this guest without replacing system tools. [Router tests](../../crates/zfsui/tests/web.rs) cover partial inventories with fixture data.
