# Guest lab

Disposable guests that run Zino and record how native commands behave. **Never run a guest script on the host.**

## Run scenarios

From the repository on x86_64 Linux with KVM, as a regular user:

```sh
just test::guests                           # Zino in a browser, every scenario
just test::guests e2e-keys                  # one browser scenario
just test::guests zfs pam                   # native probes
just test::guests --system ubuntu all       # everything on another system
```

`--system` picks what the guests run: `debian` (Debian 13, the default), `ubuntu` (Ubuntu 26.04), `pve`, which is Debian 13 with the kernel and OpenZFS of Proxmox VE 9, or `pbs`, the same with an installed Proxmox Backup Server 4. Only an installed Proxmox VE shows its own web interface, storage setup and boot tools. The fixtures come from Debian.

Unexpected results make the runner exit nonzero after printing its report. `tests/vm/capture.py --help` in the lab shell lists the scenarios; lower its `--jobs` on a small machine. `tests/fixtures/check.py` checks the saved reports without a guest.

| Native probe | What it records                                                         |
| ------------ | ----------------------------------------------------------------------- |
| `zfs`        | [Pool and inventory queries](#inventory-queries), also denied access    |
| `pam`        | [Sign-in](#pam-as-an-unprivileged-caller) through the real PAM stack    |
| `tasks`      | [Scrub, resilver and TRIM](#native-tasks) in every state                |
| `metrics`    | [Load counters](#metric-sources) around a known workload                |
| `helper`     | [sudo and socket permissions](#sudo-and-the-helper-socket)              |
| `datasets`   | [Snapshots, properties and sudo matching](#dataset-writes)              |
| `lifecycle`  | [Destroy, rollback, diff, restore and encryption](#dataset-lifecycle)   |
| `parameters` | Module parameters, their meaning and the files that set them            |
| `schedules`  | Timers, cron jobs, sanoid, `smartd` and properties that schedule work   |
| `upgrade`    | [Features of old pools](#pool-upgrade) before and after `zpool upgrade` |
| `shares`     | What Samba, the NFS server and OpenZFS list without root                |

## Try Zino by hand

```sh
just vm::up       # create or start the machine and install the working tree
just vm::reset    # throw away every change, then the same
just vm::ssh      # a shell in it, or `just vm::ssh COMMAND`
just vm::stop
```

A lasting Debian machine with four pools, a year of snapshots, encryption, accounts and shares, all invented. One disk of `backup` is offline on purpose. `admin` may change everything, `user` only looks. Every password is the name of its account, also for the SMB accounts `anna`, `ben` and `clara`; `tank-vault` opens the locked dataset. It builds a package inside the machine from the working tree, also from changes that are not committed, so its licence files are only placeholders. Only `127.0.0.1` reaches the machine. From another computer, use `ssh -L 18080:127.0.0.1:18080 HOST`.

## Pitfalls

- The first run needs network access. It pins a cloud image by checksum, [prepares](prepare-image.sh) it with kernel headers, OpenZFS and build tools, and keeps about 3 GB for each system in `.cache` of the main checkout, which all its worktrees share. A second image holds [Zino built](build-zino.sh) from the working tree. A changed script or crate builds a new image; delete old ones yourself.
- The package repositories are live. Use `--rebuild-image` to take newer packages on purpose. If the kernel headers disappear, review a newer image together with its checksum.
- Each run uses a fresh overlay and shares no host paths or disks. Only browser scenarios forward a port, from a free one on `127.0.0.1`.
- Every `*-guest.sh` first loads [lab.sh](lab.sh) and names the disks it erases. The library refuses any other machine or disk. `prepare-image.sh` and `build-zino.sh` repeat that guard, because their contents name the cached images.
- On Debian the ZFS module does not load at boot, on Ubuntu and Proxmox VE it does. The probes therefore set its parameters while it runs.
- Chromium crashes in a container without `fontconfig` and a font.
- The lab is written in Python, so that it does not check Zino with Zino's own parsers.

## Browser scenarios

Each runs in a fresh guest with its own storage. To add one, use the same name for a Playwright file in [tests/e2e](../e2e/), a [scenario class](guest/scenarios.py) and its [expected writes](../checks/e2e.py). A name missing in one of them is refused.

| Scenario           | What the browser and native state must agree on                                                                                                                                                                                                                                                                                                                                                   |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `e2e-explorer`     | Read-only mode: sign-in, inventory, external changes, denied access, a scrub over SSH that two clients find again after a restart of `serve`, local commands, history, an active unit, an empty host                                                                                                                                                                                              |
| `e2e-maintenance`  | Scrub, error scrub and TRIM with and without scripts, SMART values, a plan made stale over SSH, socket peers, a read-only helper and a stopped one                                                                                                                                                                                                                                                |
| `e2e-datasets`     | Grant boundary, `zino plan`, snapshots, properties, creation, recursive reset, clone and a replaced grant root                                                                                                                                                                                                                                                                                    |
| `e2e-socket`       | `serve` by hand after a real login: the printed tunnel with sign-in, live updates and a change, a second account with and without permission on the socket, a second start, a killed one, foreign files and owners in the runtime directory, `--port`                                                                                                                                             |
| `e2e-mountpoint`   | Paths refused by the form and by the helper, a busy child, and a filesystem that moves with its child, inherits again or is created elsewhere                                                                                                                                                                                                                                                     |
| `e2e-lifecycle`    | Comparison, refused and verified file restores, destruction, holds and clones without a helper, bookmarks, deferred origins and rollback                                                                                                                                                                                                                                                          |
| `e2e-nfs`          | NFS exports from the form to a client with its own address, owner of the top directory, a refused host name, changes by hand, locking, listed clients by version, versions and threads with a restart and their return, a restarted server and a stopped helper                                                                                                                                   |
| `e2e-smb`          | SMB shares from the form to a client as two accounts, a missing and a misplaced include, a password, owner of the top directory, an unmounted filesystem, a disconnected client, a stopped and restarted server, a change by hand, and filesystems created with permissions and share, once with a refused share                                                                                  |
| `e2e-keys`         | Encrypted creation, load, unload and change with passphrases and a key file, a shared key, `canmount=off` and a replaced grant, without key material in pages, logs, arguments, history or the journal                                                                                                                                                                                            |
| `e2e-files`        | Existing files copied to a new record size with a busy writer, a waiting reader and a stop, then compressed anew, with hard links, ACLs, attributes, owners and times compared                                                                                                                                                                                                                    |
| `e2e-sign-in`      | `serve` as an account without a login shell and a helper that root starts for it: root, a member of `sudo` and a viewer sign in; others, a locked, an expired and a renewed account do not; a member leaves the group during a session                                                                                                                                                            |
| `e2e-interruption` | A native write outlives a helper stopped by Ctrl-C, a closed terminal or SIGKILL, writes more errors than a pipe holds to a file without a name, and the next helper refuses a second write ([ADR 0030](../../docs/decisions/0030-native-writes-run-to-completion.md))                                                                                                                            |
| `e2e-service`      | `serve` as a systemd service: restarts under load while another account wants the port, the history after a restart, a downtime, SIGKILL, a full disk and a damaged file, one external HTTPS address, a socket outside loopback, a file restored only with its own grant, a stopped helper                                                                                                        |
| `e2e-settings`     | Settings in files: a file for the host, two people and an account without a home, a file edited by hand, links to a file and a directory of root, a file of someone else, and a helper killed before the new file takes the place of the old one                                                                                                                                                  |
| `e2e-provider`     | An invented identity provider instead of Linux accounts, asked through `curl` in the sandbox of the service: `zino auth test`, groups, a viewer called like a Linux account, a changed name, the file with settings, an outage that keeps everybody out, and Linux accounts after root let them in                                                                                                |
| `e2e-module`       | Parameters of the ZFS module through the service: every kind of value, one that the module refuses, both limits of the ARC in both directions, a later file, a change by hand, a left-over file, a helper killed between two values, a reset, and the module loaded again without Zino                                                                                                            |
| `e2e-schedules`    | Scrub schedules through the service: from cron to a timer and back, a stamp of earlier use, a helper killed between two steps, a stopped cron, a date of the operator, a masked timer, a running, a paused and a cancelled scrub, TRIM, a free time through its whole life, a killed helper before systemd reads the file, a file changed by hand, and a timer that runs at its date without Zino |
| `e2e-self-tests`   | Self-tests of an emulated SATA disk: a helper killed between two steps, free times and refused ones, a missing disk, a unit and a time changed by hand, a date that passes without Zino, and 24 invented disks with other times, whose names are compared with `systemd-escape`                                                                                                                   |
| `e2e-snapshots`    | Policies for snapshots with the packaged sanoid: a configuration it does not take, a helper killed between two steps, old, held and cloned snapshots and those of others, names in UTC on a host with another time, a dataset created later, a run without Zino, snapshots that fail silently, a file changed by hand, and an end that leaves every snapshot                                      |
| `e2e-missing`      | A pool exported while the service is off, its return with a new GUID, a look at the pools that no idle disk notices, and the serial number of a disk that left its bus                                                                                                                                                                                                                            |
| `e2e-support`      | `zino support` as the service, a bystander and root, with a helper that refuses its options, and without the ZFS module                                                                                                                                                                                                                                                                           |
| `e2e-upgrade`      | Pools with the features of OpenZFS 2.1: an upgrade with exactly the features of its review, a wrong name, a feature enabled in a shell meanwhile, a second review of the same pool, a command that ends early, a pool with `bootfs` and one without a grant                                                                                                                                       |

Playwright runs on the host and signs in as `alice`. A `serve` by hand listens on its socket in every scenario; root leads the forwarded port to it. It changes the guest only through named steps, one method each in the scenario class; an unknown or unused step fails the run. The guest answers with its own root readings, independent of Zino.

After every step the guest compares pool history, pool properties, local dataset properties and files below `/etc`, `/home/alice` and `/usr/local` with the state before. Only the exact expected commands and changes may appear. `strace` counts outgoing IP connections of `serve` after its listener opened, not before. A report that contains a generated password is withheld.

Fixtures only, because no guest can show it: a single failed query, different tool and module versions, a counter reset, `smartctl` on a real disk, OpenZFS 2.4 features such as default quotas and `zfs rewrite -P`, and a RAIDZ expansion. The space of single snapshots is not compared with a guest either. No Mac used a share, no account source besides the local files was present, and a running change of permissions was stopped only in fixtures. An export made together with its filesystem ran only on the invented NAS. The guest is driven only by Chromium. Screen readers, forced colors and real browser zoom were not tested.

## Renew a fixture

Write the report of a native probe outside the repository and review it before replacing anything under [tests/fixtures](../fixtures/debian-13/openzfs-2.3.9/). `tasks`, `metrics`, `helper`, `datasets`, `lifecycle`, `shares`, `parameters`, `schedules` and `upgrade` are saved whole. GUIDs and allocations change between runs.

The `zfs` report is split, and [one check](../checks/inventory.py) compares the GUIDs across its files:

- `probes.json` keeps `kernel`, `baseline`, `empty` and `denied`.
- The five `inventory-*.json` files are decoded stdout in query order (`list`, `status`, `features`, `datasets`, `properties`) from one run: `jq '.inventory[0].stdout | fromjson' report.json`. For `features`, keep only `guid`, `readonly`, `compatibility`, `feature@lz4_compress`, `feature@large_blocks` and `feature@encryption` under each pool's `properties`.
- `empty-*` and `healthy-*` hold the first two queries. Use `jq -j` for the empty listing, which has no newline.

[check.py](../fixtures/check.py) also breaks one response at a time and expects the matching rejection. The [synthetic rejection of `zfs get -j`](../fixtures/synthetic/unsupported-get.json) is invented; no tested version lacks JSON output.

## Native behavior

Recorded on Debian 13 with kernel 6.12, OpenZFS 2.3.9 and sudo 1.9.16p2 unless noted. Other versions may differ. The fixtures hold the full output.

### Pool upgrade

The same on 2.3.9, 2.4.1 and 2.4.4 unless noted.

- `zpool upgrade` enables one feature after the other and stops at the first failure. It exits 0 if nothing is left to enable, 1 for a read-only pool and for a file in `/etc/zfs/compatibility.d` with an unknown word.
- `zpool upgrade` without a pool also lists features that `compatibility` excludes.
- It leaves out `dynamic_gang_header` of 2.4, which only `zpool set` enables.
- Active at once are the features that `/sys/module/zfs/features.pool/*/activate_on_enable` marks, and also `enabled_txg`, `log_spacemap` and `spacemap_histogram`.
- Ubuntu's `zpool` skips a pool named `bpool` for GRUB, writes that to stderr and exits 0. The others upgrade it.
- A pool that is `DEGRADED` or has a checkpoint is upgraded like any other.
- On a `SUSPENDED` pool `zpool upgrade` and `zpool set` exit 1 at once with "pool I/O is currently suspended". `zpool clear` brings the pool back once its disk answers.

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

### Shares

Measured on 2026-12-24 with Samba 4.22.11 and nfs-utils 2.8.3, partly with a second machine. The [spec](../../openspec/specs/network-shares/spec.md) builds on these.

- **Unmounted filesystem:** SMB and NFS serve the empty directory below it, unless `root preexec` runs `mountpoint -q` or the export has the option `mountpoint`. Both work again after mounting. On Debian 13, Ubuntu 26.04 and Proxmox VE 9.3 a second machine got the same access before and after a reboot, from files in the form that Zino writes and without Zino installed.
- **Reading:** `testparm -s` and `/var/lib/nfs/etab` need no root. `exportfs -s` without root prints nothing and exits 0. Samba accounts and connections and `/proc/fs/nfsd/clients` need root. The latter lists no client with NFS 3, and one with 4.0 stays for a while after it unmounted.
- **Checking Samba:** `testparm` exits 0 for an unknown parameter or a missing path, so compare what it prints. After a wrong value a reload has no effect and the next start fails. The same share name in two files is merged silently. An unknown module hides its share behind "bad network name".
- **Include:** in the middle of `[global]` it takes the global lines after it into its last share. At the end of `smb.conf` it changes nothing else, and its file may be missing.
- **SMB clients** keep their access after a share changed or ended until `smbcontrol smbd close-share`, and after their entry was disabled or got a new password.
- **New files over SMB** can be written only by their owner, because `create mask` limits the ACL mask. `inherit permissions = yes` takes the permissions of the directory instead.
- **Passwords:** `smbpasswd -s` as root accepts an empty one and ignores the minimum length. More than 254 bytes fail. `-a` also enables a disabled entry. The Linux password stays, even with `unix password sync`. But with that and a `passwd chat` that fits, `smbpasswd -r` changes it for whoever knows the SMB password, once the entry is enabled; a disabled one refuses.
- **`exportfs`** cannot check a file without applying it, and its exit status proves nothing: a name it cannot resolve is skipped with 0, a missing path gives 1 although the others load. `-ra` also activates what others saved, and fills `etab` while the server is stopped; `/proc/net/rpc/nfsd` then counts 0 threads. Of two entries for one path and client the server ignores one. With `sharenfs` in use, OpenZFS reloads every export when it unmounts a filesystem. Debian comes without `/etc/exports.d`.
- **Descendants** look like empty directories to NFS clients without `crossmnt`.
- **`setuid=off`** works at once on a mounted filesystem. Mounted children show the inherited value, but still run setuid programs until they are mounted again.
- **Busy filesystem:** on Linux 7.0 the NFS server sometimes keeps one busy without a client. Only restarting the server helps.
- **NFS settings:** files in `/etc/nfs.conf.d` count after `/etc/nfs.conf`, the last name wins. Only a restart applies versions and threads, a reload does not. `vers4=n` decides only about 4.0, 4.1 and 4.2 where no file names them. Without any version the server does not start.
- **NFS restart:** it takes under a second. Clients with NFS 3 and 4.2 went on writing, one with 4.0 stood still for 102 seconds. systemd refuses the sixth start within ten seconds, for `nfs-mountd`, `nfs-idmapd` and `zfs-share` too.
- **Previous Versions:** `shadow_copy2` works with `snapdir=hidden` and refuses to write. It reads the time from the name, with one pattern per share. Files in a mounted child list versions, but none opens, even with `crossmountpoints`.
- **Mac clients:** `testparm` warns if only some shares use `fruit`. Samba announces a Time Machine target as `_adisk._tcp` while `avahi-daemon` runs. `e2e-smb` only prints that announcement, and nothing filled a target up to its limit.
- **Guests:** with Debian's `map to guest = Bad User` an unknown name becomes a guest, while a wrong password of a known one is refused.

### Mountpoints

- `zfs set mountpoint` fails while a file of the filesystem or a child is in use, and then nothing has moved. Children with an inherited mountpoint move along. The old directory is removed.
- OpenZFS mounts over a directory with contents, follows symlinks, accepts `..`, gives two filesystems the same path and creates missing parents as root with mode 0755. The helper checks all of that itself.

### Permissions and accounts

Measured with acl 2.3.2. The [spec](../../openspec/specs/file-access/spec.md) builds on these.

- `acltype` is `off` by default, and reading or writing an ACL then fails with "Operation not supported". `posix` works at once on a mounted filesystem, and children inherit it. Back at `off` the entries stay on disk but are ignored.
- Only the default ACL of a directory reaches new files; existing ones keep their permissions.
- `chmod` on a directory with an ACL changes its mask, and so what every named entry may do. With an empty mask Linux skips the ACL.
- `setfacl -R` walks into mounted children.
- `useradd -M -s /usr/sbin/nologin -U NAME` creates a locked account. `gpasswd -a` succeeds also for an existing member.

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
