# Debian 13 guest probes

From the repository root on x86_64 Linux with access to KVM, run as a regular user:

```sh
nix develop .#lab -c bash tests/vm/capture.sh      # OpenZFS pool and dataset queries
nix develop .#lab -c bash tests/vm/capture.sh pam  # unprivileged PAM checks
nix develop .#lab -c bash tests/vm/capture.sh e2e  # zfsui serve against Playwright
nix develop .#lab -c bash tests/vm/capture.sh tasks  # scrub, TRIM, resilver, events and journal access
nix develop .#lab -c bash tests/vm/capture.sh metrics  # unprivileged ARC, CPU, pressure, network and disk sources
nix develop .#lab -c bash tests/vm/capture.sh helper  # sudo, socket peers and native command privileges
nix develop .#lab -c bash tests/vm/capture.sh datasets  # snapshot and property behavior before helper changes
nix develop .#lab -c bash tests/vm/capture.sh lifecycle # create, destroy, rollback, diff, keys and openat2 natively
```

This is a lab command, not part of zfsui. It needs network access, four virtual CPUs and 4 GiB of guest RAM. The first run downloads Debian's [generic amd64 cloud image](https://cloud.debian.org/images/cloud/trixie/20261217-2695/) into the Nix store. The runner pins its SHA-512 digest. `generic` uses the regular Debian kernel rather than the cloud kernel.

Each run boots a fresh QCOW2 overlay. A NoCloud seed supplies the scenario's guest script. [The ZFS guest](zfs-guest.sh) installs matching kernel headers, `zfs-dkms` and `zfsutils-linux` from Debian with `contrib` enabled. The repositories are live, not a package snapshot. If the headers disappear, review a newer image and its checksum together rather than building for another kernel.

Only the harness creates pools. It checks the guest and disk serials first. `tank` uses a fresh 1 GiB virtual disk. `zfs` and `e2e` add two more for the `archive` mirror. `tasks` uses three disks for a mirror and its replacement. `datasets` uses the first two for `tank` and a legacy pool named `other`. No host paths are shared with the guest and there are no disk arguments. Only `e2e` forwards a port, from host `127.0.0.1:18080` into the guest. The guest sends results over virtio-serial. The runner removes the overlay, test disks and seed on exit. [The PAM guest](pam-guest.sh) installs `pamtester` and `rustc-web` and creates test accounts with random passwords that never leave the guest. Never run a guest script on the host.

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

Without a guest reference, Playwright starts `zfsui demo` on `127.0.0.1:18082` and stops it after the [browser test](../e2e/demo.spec.js). The tests check the demo marker on the dashboard, pool and dataset pages, synthetic pool values, task updates and history, the server-rendered panel without scripts, the absence of forms and session cookies, rejected writes and attempts to select live data. The [router tests](../../crates/zfsui/tests/web.rs) also exercise the reverse case: requesting demo data from `serve` cannot bypass login.

A local `strace` of the demo on x86_64 Linux during page and API reads and rejected login, logout and write attempts showed only the server executable, a loopback bind and no outgoing connections or file writes. It did not open `/dev/zfs`, account files or PAM configuration. The binary still links the PAM library for `serve`.

## The explorer end to end

`capture.sh e2e` boots [the e2e guest](e2e-guest.sh) with three virtual disks. It installs OpenZFS, creates `tank` and an account `alice` with a random password shared only with Playwright. It builds `zfsui` offline with `rustc-web` and starts `zfsui serve --read-only --port 18080` as `alice`. `socat` stands in for an SSH tunnel: QEMU forwards host `127.0.0.1:18080` to it, and it connects to zfsui's loopback listener. The guest then reads `zpool list -jp` as root, independently of zfsui, and hands that reading to the host.

[Playwright](../e2e/explorer.spec.js) runs Chromium on the host. It checks that anonymous visitors get only the sign-in form and a 401 from the API, that a wrong password creates no session, and that the table, its exact byte counts, the binary units and the API all match the root reading. Signed in, it reads `GET /api/v1/inventory` as `alice` and checks that every section has data and that pool and dataset GUIDs match across sections. It follows the tree to the pool page and the root dataset and compares the VDEV states, GUID and mount state with that response. In read-only mode it also checks that the only form is sign-out, that maintenance posts return 403 and unsupported writes return 404 or 405, that a cross-origin post is refused and that sign-out ends the session.

Playwright then changes the guest through fixed harness steps. It writes a step name to the `control` FIFO, the guest runs the matching commands as root and replies with root readings from the same queries zfsui uses. Any other name ends the loop. The steps run in this order:

| Step                            | Harness action                                                                                                                                                                                                 | Browser and API check                                                                                                                                                                                                   |
| ------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `inventory`                     | Nested filesystems, a zvol, a local quota and `archive`, a legacy mirror with one forced-faulted disk                                                                                                          | Pool rows, exact byte counts, member states, dataset types, GUIDs, mount state and property sources match root                                                                                                          |
| `change`                        | Set `compression=zstd` on `tank/media` and create snapshots on it, `tank` and `tank/volume`                                                                                                                    | Refresh shows local `zstd`. Each dataset shows only its own snapshot with the name and UTC creation time from the root reading.                                                                                         |
| `remove`                        | `zfs destroy tank/media/photos` while it is open                                                                                                                                                               | Refresh returns 404 with an explanation, no dataset details and no selected tree entry                                                                                                                                  |
| `deny`                          | `chmod 0600 /dev/zfs`                                                                                                                                                                                          | The dashboard keeps both pools marked stale with their time, the API returns 502 with `stale` data                                                                                                                      |
| `allow`                         | `chmod 0666 /dev/zfs`                                                                                                                                                                                          | The next refresh is current again                                                                                                                                                                                       |
| `scrub`                         | Write 512 MiB to `tank/fill`, then start a scrub over SSH inside the guest                                                                                                                                     | Two independent sessions see one external scrub, with no attributed actor                                                                                                                                               |
| `restart`                       | Stop `serve` with SIGTERM, run `zfsui status` and `zfsui tasks` as `alice` and as root, then start a fresh process                                                                                             | One browser context closed and one remained connected. The old session fails. Both clients sign in again and find the same ID with advancing progress                                                                   |
| `pause`, `resume`               | Pause the scrub, run `zfsui tasks` and an interrupted `zfsui tasks follow` as `alice`, then resume                                                                                                             | The same task changes state; exact paused byte counts match the independent guest reading                                                                                                                               |
| `journal`                       | Give only the guest test account `systemd-journal` membership and restart `serve`                                                                                                                              | History, previously denied, can now show ZED events                                                                                                                                                                     |
| `unit`                          | Cancel the external scrub and start `zfs-scrub@tank.service`                                                                                                                                                   | The panel identifies the active unit and History includes its start                                                                                                                                                     |
| `helper`                        | Stop the unit, cancel its paused scrub, start the helper as `alice` through a narrow sudo rule and restart `serve` without `--read-only`                                                                       | With JavaScript off, review and start a scrub and pause it from its task row                                                                                                                                            |
| `ssh-resume`                    | Resume the scrub over SSH while a stop preview is open                                                                                                                                                         | Apply refuses the stale preview. Review again, cancel the preview, then pause, resume and stop through the UI                                                                                                           |
| `observe`                       | Read native state after each browser action, including the stale refusal                                                                                                                                       | Compare scrub identity and pause state; with JavaScript on, start, suspend, resume and cancel TRIM and match the leaf state and task ID                                                                                 |
| `peer`                          | Connect as `bob`, root and `alice`                                                                                                                                                                             | File permissions reject `bob`, the helper rejects UID 0 and answers `alice`                                                                                                                                             |
| `helper-ro`, `helper-stop`      | Restart the helper with `--read-only` while a preview is open, then stop it                                                                                                                                    | The helper rejects Apply. With no helper, a preview explains how to start one. Inventory and tasks still load                                                                                                           |
| `datasets`                      | Recreate `tank/media/photos` with a snapshot `taken`, create the sibling `tank/media-old` , start the helper with `--datasets tank/media` through a literal sudo rule and run `zfsui plan` as `alice` and root | With JavaScript off, `tank` and a direct post for the sibling are refused. A single and a recursive snapshot, inheriting compression, clearing the quota and setting `atime` each match root, a taken name gets no plan |
| `ssh-atime`                     | Set `atime=on` on `tank` while an `atime` preview for `tank/media/photos` is open, changing only its source                                                                                                    | Apply refuses the stale plan; a fresh review applies                                                                                                                                                                    |
| `replace-root`, `datasets-stop` | Rename `tank/media` to `tank/moved`, create a new `tank/media`, then stop the helper                                                                                                                           | The page reports a renamed or replaced grant and offers no form                                                                                                                                                         |
| `empty`                         | Run `zpool export -a`                                                                                                                                                                                          | The dashboard shows no pools and no error, the API returns empty data                                                                                                                                                   |

The runner limits disk reads to 2 MiB/s and the guest limits in-flight scrub I/O so the scrub lasts past the restart. For TRIM the guest adds a `dm-delay` mapping over `vdb` with a 10 ms write delay, 128 KiB TRIM extents and a queue limit of one. This keeps discards observable without adding rate options to the helper. The guest uses a temporary loopback SSH listener and a guest-only key restricted to `zpool scrub tank`. No SSH port is forwarded. The harness stops that listener after each SSH command. Inventory steps allow two seconds for the previous shared reading to expire.

The local commands must match the root reading of the same step, refuse root and leave storage and the watched paths unchanged. Before each step and after the server stops, the guest compares `zpool history`, pool properties other than space accounting and locally set dataset properties with the state recorded after the previous step. It also lists files changed under `/etc`, `/home/alice` and `/usr/local` since then. Only the harness may start or stop units or edit group membership. Until `helper`, storage must not change between harness steps. From then on the runner also checks the exact sequence of nine maintenance and five dataset commands in pool history and the four resulting changes to locally set properties of `tank/media` and its descendants. Any other difference fails the run. The guest withholds the report if the generated password appears in either process log. The runner requires all steps, passing Playwright tests and clean exits.

After each `serve` listener opens, the harness attaches `strace` to the process and its descendants. It counts IP destinations in `connect`, `sendto` and `sendmsg`, without exporting addresses or payloads. The check excludes startup before attachment. The browser test advances the page clock and simulates hidden visibility to check keepalives. Separate router tests exercise the actual session deadlines.

A failure of a single query cannot be induced on this guest without replacing system tools. [Router tests](../../crates/zfsui/tests/web.rs) cover partial inventories with fixture data.

## Task observation for 0.2

`capture.sh tasks` boots [the tasks guest](tasks-guest.sh) on the same image and OpenZFS 2.3.9. It also installs `zfs-zed`, which `--no-install-recommends` would skip. The runner throttles reads on the three test disks to 8 MiB/s and passes discards through, so scrub, resilver and TRIM run long enough to observe. The guest lowers `zfs_trim_extent_bytes_max` to 1 MiB; with the default 128 MiB extents a TRIM limited by `-r` finished within a second. `tank` is a mirror of two disks holding 512 MiB of random data. This probe runs the administrator commands locally. The end-to-end scenario above uses SSH. A system account `watcher` reads, with no supplementary groups unless a probe adds `systemd-journal`. The runner checks the report with [the tasks check](../fixtures/tasks.jq), which also validates the saved [tasks.json](../fixtures/debian-13/openzfs-2.3.9/tasks.json).

After each harness step `watcher` ran `zpool status -jpt`, plus `systemctl show` for the unit involved:

| Stage                  | Harness step                                  | Reader observation                                                                                   |
| ---------------------- | --------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| `scrub-running`        | `zpool scrub tank`                            | `scan_stats.function` `SCRUB`, `state` `SCANNING`, `scrub_pause` `0`, exact byte counts as strings   |
| `scrub-paused`         | `zpool scrub -p`                              | `state` stays `SCANNING`; only `scrub_pause` holds the pause time                                    |
| `scrub-cancelled`      | `zpool scrub -s`                              | `CANCELED` with an `end_time`                                                                        |
| `timer-scrub-running`  | `systemctl start zfs-scrub@tank.service`      | A new `start_time`; the unit is `active` with an `InvocationID`                                      |
| `timer-scrub-stopped`  | `systemctl stop` on that unit                 | Its `ExecStop` pauses the scrub; the unit is `inactive` with `Result=success`                        |
| `timer-scrub-finished` | Start the unit again, wait for the scrub      | `FINISHED` with the same `start_time`, so the same scrub resumed under a new `InvocationID`          |
| `trim-running`         | `zpool trim -r 16M tank`                      | Per leaf vdev: `trim_state` `ACTIVE`, `trimmed`, `to_trim`, `trim_time`. `scan_stats` is unaffected. |
| `trim-suspended`       | `zpool trim -s`                               | `SUSPENDED`                                                                                          |
| `trim-finished`        | `systemctl start zfs-trim@tank.service`, wait | `COMPLETE`. The resumed TRIM kept its rate limit. `trim_time` changes with every action.             |
| `resilver-running`     | `zpool replace tank /dev/vdc /dev/vdd`        | `RESILVER`, `SCANNING`; the new leaf reports `scan_processed`                                        |
| `resilver-finished`    | `zpool wait -t resilver,replace`              | `FINISHED`; `vdc` has left the mirror                                                                |

Other results for `watcher`:

- `zpool events -v` exited 255 with `cannot get event: permission denied`. `zpool history -il tank` exited 1 with `permission denied`. `zpool events -j` is rejected as an invalid option, so 2.3.9 has no JSON event output. The report keeps one `zpool events -v` as root under `root_reference`, as a harness comparison only. Its scrub, TRIM and resilver events carry `pool_guid`, `time` and `eid` but no user.
- Without `systemd-journal`, `journalctl` exited 1 with `No journal files were opened due to insufficient permissions`. Both journal directories are `2755 root systemd-journal`. With the group it read ZED's lines, for example `eid=51 class=scrub_start pool='tank'`. They identify the pool by name only and arrive slightly out of `eid` order when zedlets run in parallel. It also read systemd's start, stop and deactivation messages for both units, with `INVOCATION_ID`, `JOB_RESULT` and `__CURSOR`.
- `systemctl` read unit files, unit state and timers over D-Bus without extra groups. `systemctl list-timers --output=json` works on systemd 257; its `left` field equals `next` there.

Debian ships disabled `zfs-scrub-monthly@`, `zfs-scrub-weekly@`, `zfs-trim-monthly@` and `zfs-trim-weekly@` timer templates with preset `enabled`, and an active `/etc/cron.d/zfsutils-linux`. The cron job scrubs every healthy pool on the second Sunday and trims NVMe-only pools on the first Sunday, unless the user property `org.debian:periodic-scrub` or `org.debian:periodic-trim` on the root dataset says otherwise. Enabling a timer instance therefore schedules a second scrub source. The guest enabled `zfs-scrub-monthly@tank.timer` and `zfs-trim-weekly@tank.timer` only to record their calendars; neither fired during the run.

## Metric sources for 0.2

`capture.sh metrics` boots [the metrics guest](metrics-guest.sh) on the same image with four CPUs. It creates `tank` as a mirror of `vdb` and `vdc` with a 32 MiB zvol and leaves `vdd` raw. A system account `watcher` without supplementary groups reads each candidate source twice around a known workload, together with `/proc/uptime`. The runner checks the report with [the metrics check](../fixtures/metrics.jq), which also validates the saved [metrics.json](../fixtures/debian-13/openzfs-2.3.9/metrics.json).

| Source                           | Mode | Observation                                                                                                                                                                                                                                                                                                                                                                                         |
| -------------------------------- | ---- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/proc/spl/kstat/zfs/arcstats`   | 0644 | `size`, `c` and `c_max` in bytes. `size` grew by more than 200 MiB after 256 MiB of pool writes and reads.                                                                                                                                                                                                                                                                                          |
| `/proc/stat`                     | 0444 | Ten fields on the `cpu` line. One busy CPU out of four gave 25.5 % busy from the first eight, without `idle` and `iowait`.                                                                                                                                                                                                                                                                          |
| `/proc/pressure/{cpu,memory,io}` | 0666 | `some` and, for memory and I/O, `full` with `avg10`, `avg60`, `avg300` and a cumulative `total` in microseconds.                                                                                                                                                                                                                                                                                    |
| `/proc/net/dev`                  | 0444 | `lo` and `ens3`. 16 MiB over loopback counted 16836200 received bytes, payload plus headers.                                                                                                                                                                                                                                                                                                        |
| `/proc/diskstats`                | 0444 | Sectors are 512 bytes: 32 MiB written to `vdd` with `O_DIRECT` counted exactly 33554432 bytes. Partitions repeat their disk's I/O, `zd0` stacks on the pool disks, and `/sys/block` lists whole devices only. udev's probing at boot gave `fd0`, `sr0`, `zd0` and the unused `vdd` read I/O; only `sr1` had none. `removable` is 1 for `fd0`, `sr0` and `sr1` and 0 for the virtio disks and `zd0`. |

All reads succeeded with empty stderr. The run does not cover other kernels, containers that hide `/proc` entries, a host without the ZFS module or physical NICs.

## Write helper for 0.3

`capture.sh helper` boots [the helper guest](helper-guest.sh) on the same image with `tank` on the throttled `vdb`. `alice` may run anything with `sudo` without a password; `bob` may run only `/usr/bin/env`, as a narrow helper rule would allow. Each probe runs with a 30-second limit. The runner checks the report with [the helper check](../fixtures/helper.jq), which also validates the saved [helper.json](../fixtures/debian-13/openzfs-2.3.9/helper.json).

| Question                    | Observation                                                                                                                                                                                                                                                                                                                  |
| --------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| What does sudo pass on?     | sudo 1.9.16p2 runs as root with `SUDO_UID=1001`, `SUDO_USER=alice` and a reset `PATH`.                                                                                                                                                                                                                                       |
| Can the caller change that? | With `ALL`, sudo implies `SETENV`: `sudo ZFSUI_EVIL=1 …`, `--preserve-env=PATH` and even `SUDO_UID=1002 SUDO_USER=bob` reached the root process. With the narrow rule, sudo refused `ZFSUI_EVIL` and `SUDO_UID` and every other command.                                                                                     |
| Who reaches the socket?     | A root process created `/run/zfsui/1001.sock` (directory `0755 root`, socket `0600 alice`). `alice` connected and `SO_PEERCRED` reported UID 1001. `bob` got `Permission denied`. Root connected and was refused after `SO_PEERCRED` reported UID 0. `alice` could not remove the socket, and the server removed it on exit. |
| Which commands need root?   | As `alice`, `zpool scrub` and `zpool trim` were denied; `zpool status -jpt` worked. As root, start, pause, resume and stop changed `scan_stats` as in the [task lab](#task-observation-for-02), and TRIM moved `ACTIVE`, `SUSPENDED`, `ACTIVE`, `CANCELED`.                                                                  |
| How does `zpool` refuse?    | A second scrub, a second pause, stopping without a scrub and cancelling without a TRIM all exit non-zero with a reason. `zpool scrub -- -h` reports that a name must begin with a letter.                                                                                                                                    |

Consequences for the helper: identify the operator by `SUDO_UID` but print it at startup, because a full sudo rule lets the caller choose it; recommend a rule for `zfsui helper` alone; clear the environment and use absolute paths for every command; check `SO_PEERCRED` in addition to the socket mode, because root passes the mode.

## Dataset writes for 0.3

`capture.sh datasets` runs [native commands](datasets-guest.sh) in a fresh Debian 13 guest. It does not run a dataset-capable zfsui helper. The [fixture check](../fixtures/datasets.jq) compares successful reads, refusals and state transitions in both the live report and the [saved capture](../fixtures/debian-13/openzfs-2.3.9/datasets.json). Each probe records the user, argv, exit code and both output streams. Guest setup commands are not probes.

On kernel `6.12.122+deb13-amd64` and OpenZFS 2.3.9, `alice` and root got the same JSON for the following readings. `alice` could not run `zfs snapshot`, `set` or `inherit` without delegation. The denied `set` exited 255, the other two exited 1. Treat any nonzero exit as a failure.

| Reading                                                                                | Observation                                                                                                                                                                            |
| -------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `zfs get -jp -t filesystem,volume guid,compression,atime,recordsize,quota,reservation` | Numeric values are decimal strings, including byte counts. On a volume `atime`, `recordsize` and `quota` are `-` with source `NONE`.                                                   |
| `zfs list -jp -t snapshot -o name,guid,creation -r -- tank/media`                      | The `datasets` object is keyed by full snapshot name. Each `SNAPSHOT` has `dataset`, `snapshot_name` and `createtxg`. `properties.creation.value` is Unix seconds as a decimal string. |
| Same snapshot query without any snapshots                                              | Exit 0, `datasets: {}` and `no datasets available` on stderr. A missing target or denied device access exited 1 instead.                                                               |
| `/sys/module/zfs/parameters/zfs_max_recordsize`                                        | Both accounts read `16777216`. This host limit does not establish pool support.                                                                                                        |

With `-d 1` instead of `-r`, `alice` saw only the selected filesystem's own snapshots or the selected volume's own snapshots. One `zfs snapshot --` invocation with five explicit names across the subtree gave all five the same creation transaction group. In a separate attempt a collision on the last name left only the pre-existing snapshot. A snapshot of `tank/locked` succeeded with `keystatus=unavailable` before and after. Renaming a child preserved its GUID; recreating the old name produced a different GUID.

`zfs set --` and `zfs inherit --` accepted the end-of-options marker. Setting `compression=zstd` on `tank/media` changed the source on `photos` to `INHERITED` from `tank/media`. The local override on `local` shielded `local/child`; `tank/media-old` still inherited from `tank`. Inheriting `compression`, `atime` and `recordsize` restored their prior sources. `atime=off` appeared as `noatime` on the mounted filesystem. `recordsize=1048576` succeeded on `tank`'s filesystem. The legacy pool `other` had `large_blocks` and `zstd_compress` disabled and rejected both the large record size and Zstandard.

`quota` and `reservation` rejected inheritance. Setting either to `none` returned its value to `0` with source **LOCAL**, unlike the initial `0` with source **DEFAULT**. A zvol accepted `reservation` but not `quota`. An unsatisfiable reservation and a non-power-of-two record size failed.

For sudo 1.9.16p2 the only `NOPASSWD` entry used `/usr/bin/echo helper --datasets tank/media`. `sudo -n` allowed that invocation and refused the parent, sibling, child, extra arguments and omitted option. This tests matching of the argument string, not how the future executable parses argv or enforces the grant on its socket.

## Dataset lifecycle for 0.3

`capture.sh lifecycle` runs [native commands](lifecycle-guest.sh) in a fresh Debian 13 guest before any helper change for the [dataset lifecycle](../../openspec/changes/add-dataset-lifecycle/design.md). The [fixture check](../fixtures/lifecycle.jq) verifies the live report and the [saved capture](../fixtures/debian-13/openzfs-2.3.9/lifecycle.json). Passphrases go to standard input from a file in guest RAM and never appear in the report.

On kernel `6.12.122+deb13-amd64` and OpenZFS 2.3.9:

| Area                        | Observation                                                                                                                                                                                                                                                                                                                                                                                                                      |
| --------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Readings without privileges | `alice` and root got the same output from `zfs get -jp -t all origin,clones,…`, `zfs holds -H -r` and `zfs destroy -nvp`. `zfs holds` has no `-j`. A recursive snapshot dry run lists one `destroy` line per snapshot and a `reclaim` line.                                                                                                                                                                                      |
| Dry runs                    | `zfs destroy -nvp` succeeds for a held snapshot; only the real destroy refuses. Holds must be read separately.                                                                                                                                                                                                                                                                                                                   |
| Comparison                  | `zfs diff` needs root or the `diff` delegation, also against the live dataset. Output is tab-separated with absolute paths below the mountpoint; a rename has two paths; a space is `\0040`, a newline `\0012`. 3000 new files produced 3008 lines and 86 KB.                                                                                                                                                                    |
| Snapshot files              | `alice` cannot read a `0600` root file below `.zfs/snapshot`; root can.                                                                                                                                                                                                                                                                                                                                                          |
| Dependents                  | Destroying a snapshot with a clone, a held snapshot or a filesystem with children exits 1 with the reason. Rolling back past a newer snapshot needs `-r`; a clone of a newer snapshot blocks it without `-R`.                                                                                                                                                                                                                    |
| Busy rollback               | Rolling back with a process inside the filesystem succeeded and kept the mount.                                                                                                                                                                                                                                                                                                                                                  |
| Creation                    | `zfs create -o recordsize=1M -o atime=off` reports both as local. `-b 16K` on a volume reports `volblocksize` 16384 as default, because 16K is the default. Creating below a volume or over a taken name exits 1.                                                                                                                                                                                                                |
| Encryption                  | `create`, `load-key` and `change-key` read the passphrase from a non-terminal standard input without confirmation. A passphrase under 8 characters exits 1; a wrong one and unloading a mounted key exit 255. A `file://` key loads without input. Neither `zpool history -il` nor the journal contained the passphrase.                                                                                                         |
| `openat2`                   | With `RESOLVE_NO_XDEV`, a path through `.zfs/snapshot/b` fails with `EXDEV` because the snapshot is its own mount. Opening the snapshot directory with `RESOLVE_BENEATH` and `RESOLVE_NO_SYMLINKS` works and has a different device; below it, all three flags work, a symlink fails with `ELOOP`, `..` and another mount with `EXDEV`, and `O_EXCL` on an existing name with `EEXIST`. A 64 MiB sparse file occupies one block. |
