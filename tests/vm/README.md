# Debian 13 guest lab

Disposable guests that run Zino and record how native commands behave. **Never run a guest script on the host.**

## Run scenarios

From the repository root on x86_64 Linux with KVM, as a regular user:

```sh
nix develop .#lab -c tests/vm/capture.py all        # every scenario
nix develop .#lab -c tests/vm/capture.py e2e        # Zino in a browser
nix develop .#lab -c tests/vm/capture.py e2e-keys   # one browser scenario
nix develop .#lab -c tests/vm/capture.py zfs pam    # native probes
```

Unexpected results make the runner exit nonzero after printing its report. `--help` lists the scenarios; lower `--jobs` on a small machine. `tests/fixtures/check.py` checks the saved reports without a guest.

| Native probe | What it records                                                       |
| ------------ | --------------------------------------------------------------------- |
| `zfs`        | [Pool and inventory queries](#inventory-queries), also denied access  |
| `pam`        | [Sign-in](#pam-as-an-unprivileged-caller) through the real PAM stack  |
| `tasks`      | [Scrub, resilver and TRIM](#native-tasks) in every state              |
| `metrics`    | [Load counters](#metric-sources) around a known workload              |
| `helper`     | [sudo and socket permissions](#sudo-and-the-helper-socket)            |
| `datasets`   | [Snapshots, properties and sudo matching](#dataset-writes)            |
| `lifecycle`  | [Destroy, rollback, diff, restore and encryption](#dataset-lifecycle) |
| `shares`     | What Samba, the NFS server and OpenZFS list without root              |

## Pitfalls

- The first run needs network access. It pins a Debian image by checksum, [prepares](prepare-image.sh) it with kernel headers, OpenZFS and build tools, and keeps about 3 GB in `~/.cache/zino-lab`. A second image holds [Zino built](build-zino.sh) from the working tree. A changed script or crate builds a new image; delete old ones yourself.
- Debian's repositories are live. Use `--rebuild-image` to take newer packages on purpose. If the kernel headers disappear, review a newer image together with its checksum.
- Each run uses a fresh overlay and shares no host paths or disks. Only browser scenarios forward a port, from a free one on `127.0.0.1`.
- Every `*-guest.sh` first loads [lab.sh](lab.sh) and names the disks it erases. The library refuses any other machine or disk. `prepare-image.sh` and `build-zino.sh` repeat that guard, because their contents name the cached images.
- The ZFS module does not load at boot, because some probes set its parameters.
- Chromium crashes in a container without `fontconfig` and a font.
- The lab is written in Python, so that it does not check Zino with Zino's own parsers.

## Browser scenarios

Each runs in a fresh guest with its own storage. To add one, use the same name for a Playwright file in [tests/e2e](../e2e/), a [scenario class](guest/scenarios.py) and its [expected writes](../checks/e2e.py). A name missing in one of them is refused.

| Scenario           | What the browser and native state must agree on                                                                                                                                                                                                                                                                  |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `e2e-explorer`     | Read-only mode: sign-in, inventory, external changes, denied access, a scrub over SSH that two clients find again after a restart of `serve`, local commands, history, an active unit, an empty host                                                                                                             |
| `e2e-maintenance`  | Scrub, error scrub and TRIM with and without scripts, SMART values, a plan made stale over SSH, socket peers, a read-only helper and a stopped one                                                                                                                                                               |
| `e2e-datasets`     | Grant boundary, `zino plan`, snapshots, properties, creation, recursive reset, clone and a replaced grant root                                                                                                                                                                                                   |
| `e2e-mountpoint`   | Paths refused by the form and by the helper, a busy child, and a filesystem that moves with its child, inherits again or is created elsewhere                                                                                                                                                                    |
| `e2e-lifecycle`    | Comparison, refused and verified file restores, destruction, holds and clones without a helper, bookmarks, deferred origins and rollback                                                                                                                                                                         |
| `e2e-nfs`          | NFS exports from the form to a client with its own address, owner of the top directory, a refused host name, changes by hand, locking, listed clients by version, versions and threads with a restart and their return, a restarted server and a stopped helper                                                  |
| `e2e-smb`          | SMB shares from the form to a client as two accounts, a missing and a misplaced include, a password, owner of the top directory, an unmounted filesystem, a disconnected client, a stopped and restarted server, a change by hand, and filesystems created with permissions and share, once with a refused share |
| `e2e-keys`         | Encrypted creation, load, unload and change with passphrases and a key file, a shared key, `canmount=off` and a replaced grant, without key material in pages, logs, arguments, history or the journal                                                                                                           |
| `e2e-files`        | Existing files copied to a new record size with a busy writer, a waiting reader and a stop, then compressed anew, with hard links, ACLs, attributes, owners and times compared                                                                                                                                   |
| `e2e-interruption` | A native write outlives a helper stopped by Ctrl-C, a closed terminal or SIGKILL, and the next helper refuses a second write ([ADR 0030](../../docs/decisions/0030-native-writes-run-to-completion.md))                                                                                                          |

Playwright runs on the host and signs in as `alice`. It changes the guest only through named steps, one method each in the scenario class; an unknown or unused step fails the run. The guest answers with its own root readings, independent of Zino.

After every step the guest compares pool history, pool properties, local dataset properties and files below `/etc`, `/home/alice` and `/usr/local` with the state before. Only the exact expected commands and changes may appear. `strace` counts outgoing IP connections of `serve` after its listener opened, not before. A report that contains a generated password is withheld.

Fixtures only, because no guest can show it: a single failed query, different tool and module versions, a counter reset, `smartctl` on a real disk, OpenZFS 2.4 features such as default quotas and `zfs rewrite -P`, and a RAIDZ expansion. The guest is driven only by Chromium. Screen readers, forced colors and real browser zoom were not tested.

## Renew a fixture

Write the report of a native probe outside the repository and review it before replacing anything under [tests/fixtures](../fixtures/debian-13/openzfs-2.3.9/). `tasks`, `metrics`, `helper`, `datasets`, `lifecycle` and `shares` are saved whole. GUIDs and allocations change between runs.

The `zfs` report is split, and [one check](../checks/inventory.py) compares the GUIDs across its files:

- `probes.json` keeps `kernel`, `baseline`, `empty` and `denied`.
- The five `inventory-*.json` files are decoded stdout in query order (`list`, `status`, `features`, `datasets`, `properties`) from one run: `jq '.inventory[0].stdout | fromjson' report.json`. For `features`, keep only `guid`, `readonly`, `compatibility`, `feature@lz4_compress`, `feature@large_blocks` and `feature@encryption` under each pool's `properties`.
- `empty-*` and `healthy-*` hold the first two queries. Use `jq -j` for the empty listing, which has no newline.

[check.py](../fixtures/check.py) also breaks one response at a time and expects the matching rejection. The [synthetic rejection of `zfs get -j`](../fixtures/synthetic/unsupported-get.json) is invented; no tested version lacks JSON output.

## Native behavior

Recorded on Debian 13 with kernel 6.12, OpenZFS 2.3.9 and sudo 1.9.16p2 unless noted. Other versions may differ. The fixtures hold the full output.

### Pool queries

Unprivileged `zpool list -jp` without pools exits 0 with **zero bytes** on stdout, while `zpool status -j` prints an empty `pools` object. [ADR 0012](../../docs/decisions/0012-pool-summary-parser.md) therefore needs both to report an empty host. `list -p` gives byte counts as decimal strings, `status -j` human-readable ones.

### Inventory queries

`nobody` could read all five queries (`zpool list`, `status` and `get`, `zfs list` and `get`), because `/dev/zfs` is `0666`. With `0600` all five exit 1 with empty stdout and a permission error. Without pools, `zfs list` exits 0 with empty `datasets` and `no datasets available` on stderr. A volume has `-` as mount state. A locked dataset reports `keystatus=unavailable`.

### PAM as an unprivileged caller

`pamtester` and [Zino's binding](../../crates/zino/examples/pam-check.rs), each as the named caller:

- Only the caller's own password verifies. Another account's correct one is denied.
- Locked and expired accounts are denied. An account that must change its password passes `authenticate`; only `acct_mgmt` reports it, and `common-account` returns early for it. Accept nothing but `PAM_SUCCESS`.
- `common-auth` uses `nullok`, so an empty password could pass. Zino rejects it before calling PAM.
- The `login` service adds `pam_nologin` and a three-second delay after a failure. `other` has neither.
- [`access-check`](../../crates/zino/examples/access-check.rs) sends requests through the real router: denied accounts get 401, a broken PAM stack 503, neither a cookie. An expired or signed-out cookie gets 401.

### Native tasks

- A scan keeps its `start_time` across pause, resume and a restarted unit. While paused, `state` stays `SCANNING` and only `scrub_pause` changes.
- Stopping `zfs-scrub@.service` pauses the scrub. Starting it again resumes the same scrub under a new `InvocationID`.
- TRIM is reported per leaf vdev as `ACTIVE`, `SUSPENDED`, `COMPLETE` or `CANCELED`. `trim_time` changes with every action, so it is no identity.
- `zpool events` and `zpool history` are denied without root, and there is no `zpool events -j`. Events carry no user.
- Reading the journal needs `systemd-journal`. ZED's lines name the pool, not its GUID, and can arrive out of order. `systemctl` needs no extra group.
- Debian's active `/etc/cron.d/zfsutils-linux` scrubs every healthy pool on the second Sunday and trims NVMe-only pools on the first, unless `org.debian:periodic-scrub` or `org.debian:periodic-trim` says otherwise. The timer templates are disabled; enabling one adds a second schedule.

### Metric sources

An account without extra groups can read `arcstats`, `/proc/stat`, `/proc/pressure/*`, `/proc/net/dev` and `/proc/diskstats`. Sectors there are always 512 bytes. Partitions repeat the I/O of their disk, and zvols stack on the pool disks. udev reads every device at boot, so I/O alone does not hide unused ones; `removable` marks floppy and CD drives. Containers, physical network cards and hosts without the ZFS module were not probed.

### Sudo and the helper socket

- sudo passes `SUDO_UID` and resets `PATH`. With an `ALL` rule the caller can set any variable, even `SUDO_UID`. A narrow rule refuses that and every other command.
- Another account cannot connect to the `0600` socket or remove it. Root passes the mode, so the helper also checks `SO_PEERCRED`.
- `zpool scrub` and `zpool trim` need root. A second scrub or pause, and stopping without work, exit nonzero with a reason. `zpool scrub -- -h` is refused as a name.

### Dataset writes

- `alice` reads the same properties and snapshots as root, but cannot snapshot, `set` or `inherit`. Exit codes of refusals vary (1 or 255); treat every nonzero one as a failure.
- On a volume, `atime`, `recordsize` and `quota` are `-` with source `NONE`.
- One `zfs snapshot` with several names gives all the same transaction group. A collision on one name creates none. A locked dataset can be snapshotted.
- Renaming keeps the GUID; recreating the name gives a new one.
- `quota` and `reservation` refuse `inherit`. `none` leaves `0` with source `LOCAL`, unlike the initial `DEFAULT`.
- Without `large_blocks` or `zstd_compress` a pool refuses large records or Zstandard. `/sys/module/zfs/parameters/zfs_max_recordsize` is readable by everyone.
- `sync` can be set and inherited on filesystems and volumes, also on 2.4.1 and 2.4.4.
- A literal sudoers entry with `helper --datasets tank/media` refuses parent, sibling, child, extra arguments and the missing option.

### Dataset lifecycle

The [spec](../../openspec/specs/dataset-lifecycle/spec.md) builds on these.

- **Dry runs:** `zfs destroy -nvp` succeeds for a held snapshot, so read holds separately; `zfs holds` has no `-j`. For a dataset it lists neither bookmarks nor a reclaim estimate. Sibling order varies. The real `zfs destroy` skips missing snapshot names with exit 0 (2.4.4).
- **Dependents:** clones, holds and children block a destroy. Rollback past a newer snapshot needs `-r`, past its clone `-R`. A process inside the filesystem does not block it.
- **Bookmarks:** one survives its snapshot. Rollback with `-r` removes bookmarks newer than the target and keeps one of the same transaction group.
- **Deferred origins:** the dry run of a clone does not mention that destroying it also removes an origin with `defer_destroy=on`.
- **Comparison:** `zfs diff` needs root or the `diff` delegation. Its output has absolute paths, two for a rename, and escapes such as `\0040` for a space.
- **Creation:** a `-b 16K` volume reports its block size as default, because 16K is the default.
- **Encryption:** `create`, `load-key` and `change-key` read a passphrase from standard input without a terminal or confirmation. Fewer than 8 characters exit 1, a wrong one 255. A mounted key cannot be unloaded. History and journal never contained the passphrase.
- **Restore:** a snapshot below `.zfs/snapshot` is its own mount, so `RESOLVE_NO_XDEV` on a path through it fails with `EXDEV`. Below the opened snapshot all flags work: a symlink gives `ELOOP`, `..` and another mount `EXDEV`. `O_TMPFILE` with `linkat` works and returns `EEXIST` for a taken name.

## Probe pools and disks by hand

[`pools-probe.sh`](pools-probe.sh) belongs to the postponed [pool management design](../../openspec/changes/add-pool-management/design.md#probe-results), and `capture.py` does not run it. It needs a disposable QEMU guest with 16 SCSI data disks, whose slots and serials it checks: 13 and 14 are larger, 15 is 512e, 16 is 4Kn. It refuses any other machine, **erases these disks** and creates the user `alice` and temporary sudo rules, so take a snapshot first. The guest needs `jq`, `smartmontools`, `lvm2`, `mdadm`, `nfs-kernel-server`, `psmisc` and `parted`.

```sh
sudo bash pools-probe.sh RESULTS inventory create import export devices sudo smart
```

Each section writes `RESULTS/SECTION.json`. These steps need the hypervisor:

| Step                              | Before                                                             | On the hypervisor                                                               | After                                                                                              |
| --------------------------------- | ------------------------------------------------------------------ | ------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| Export with a zvol in use         | `hang-opened`, `hang-mounted` or `hang-swap`, one at a time        | Reset the guest                                                                 | Any section cleans up                                                                              |
| Interrupted resilver or expansion | `hold-resilver` or `hold-expand`                                   | Reset the guest                                                                 | `state`, then set the module parameter in `/etc/modprobe.d/zino-probe.conf` to 0 and `state` again |
| Pulled, returned and swapped disk | Add disks in slots 17 and 18, create a mirror `probe-pull` on them | Unplug slot 18, plug it in again, then plug in a new volume with another serial | `state` after each step; repeat with an idle pool                                                  |

`state` only reads and accepts a missing or swapped disk.
