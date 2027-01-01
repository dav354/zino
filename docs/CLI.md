# Command line guide

The commands of Zino and what the helper can be allowed to do. This guide starts both by hand; the [installed services](INSTALL.md) take the same options. An unknown command or option prints the usage and exits 2.

```text
zino serve [--read-only] [--port PORT] [--origin https://NAME]
zino status
zino tasks [follow]
zino support [--names] [--no-log]
zino plan scrub start|errors|pause|stop POOL
zino plan trim start|suspend|cancel POOL
zino plan snapshot DATASET@NAME [--recursive]
zino plan set DATASET PROPERTY=VALUE
zino plan inherit DATASET PROPERTY
sudo zino helper [--user NAME] [--read-only | [--datasets DATASET... [--restore] [--shares [--smb-users] [--accounts]]] [--schedules] [--pool-upgrade POOL...] [--module-parameters]]
zino --version
zino --help
```

## Run the web interface

```text
$ ./zino serve --read-only
Mode       foreground · read-only
Listen     /run/user/1000/zino.sock
Connect    ssh -L 8080:/run/user/1000/zino.sock alice@nas
Open       http://localhost:8080
Login      alice via PAM (service login)
Install    none
```

Run it as an existing unprivileged account, run the printed command on your own computer and sign in with that account's name and Linux password. If 8080 is taken there, use any other port in the command and the address. Only this account and root can connect ([ADR 0057](decisions/0057-foreground-socket.md)). Ctrl-C ends the interface and its sessions.

The directory `/run/user/UID` comes with a login and goes with the last one, and the socket with it. To keep `serve` in `tmux` reachable after you log out, run `loginctl enable-linger` once. Without a login, as after `su`, `serve` stops and says so.

A browser cannot open a socket. On the same computer, listen on a port:

```sh
zino serve --port 8080                     # then http://127.0.0.1:8080
ssh -L 8080:127.0.0.1:8080 nas             # from another computer, with the same port on both sides
```

`--port` accepts 1 to 65535. Every account of the host can connect to it and, while Zino is stopped, take it and show a copied sign-in page. Never expose the plain HTTP form on the LAN.

With `--read-only`, the server rejects every change, even while a helper runs.

`--origin https://nas.example` names the address of a [reverse proxy](INSTALL.md#https) that Zino accepts besides the local ones. A proxy under another account needs `--port`.

Live tasks need no extra rights. Their history needs permission to read the system journal, for example through the group `systemd-journal` on Debian. That group grants broad log access. After a change of groups, log in again and restart `serve`.

## Allow changes

Start the [helper](decisions/0022-foreground-helper.md) in a second terminal, from the same account and with the same root-owned build:

```sh
/usr/local/bin/zino serve                  # terminal 1
sudo /usr/local/bin/zino helper            # terminal 2
```

Check the account it prints. While it runs, **any process of that account** can request the allowed operations; the helper checks the account and the native state, not the browser session. Never start `serve` with `sudo`.

**Apply** works once, in the same session, for two minutes, and stops if the state changed after the review. A change over SSH can still race the final native command. If the reply is lost, check **Tasks** or the native state before you retry. Zino never retries.

`--user NAME`, before the other options, serves that account instead of the one that ran sudo. Root needs it on a host without sudo, and the installed helper uses it for `zino`.

Ctrl-C stops the helper once the requests it is working on are answered, after at most 60 seconds. Reading still works and native work continues, including a change that is still running. Until that ends, every helper on the host refuses further changes as busy.

`sudo zino helper --read-only` reads SMART values but refuses changes.

### Control scrubs and TRIM

The plain `helper` command allows scrub and TRIM on every imported pool. Use a narrow sudoers rule, with a binary and parent directories that `alice` cannot replace:

```sudoers
alice ALL=(root) /usr/local/bin/zino helper, /usr/local/bin/zino helper --read-only
```

Do not grant `ALL` commands or `SETENV` for this. They let the caller override `SUDO_UID`.

Choose **Start scrub** or **Start TRIM** on a pool. The pool page and the task row pause, resume or stop the work. If a pool lists data errors, **Scrub damaged files** reads only the affected blocks. Work without a matching systemd unit is shown as **External**, because Zino cannot know who started it.

### Snapshots and dataset properties

Name one existing filesystem or volume to also allow dataset changes there and below:

```sh
sudo /usr/local/bin/zino helper --datasets tank/media
```

```sudoers
alice ALL=(root) /usr/local/bin/zino helper --datasets tank/media
```

Repeat `--datasets` for more than one. If one of them is missing or cannot be read, the helper names it at its start, serves everything else and takes it up once it is there, without a restart. An invalid name ends the helper with exit status 2.

Write each grant into sudoers literally, with every option below that you use and never with a wildcard ([ADR 0023](decisions/0023-dataset-write-scope.md)). A pool name grants its whole tree; `tank/media-old` is outside `tank/media`. A rename or a new dataset under the same name ends the grant until you restart the helper. If the host itself runs from a dataset in the grant, the review of a change to it says so and nothing is refused. The grant limits which datasets change, not space: snapshots and reservations still use pool capacity.

A dataset page offers these actions, or says why one is unavailable. Select a snapshot under **Snapshots** for everything that starts from one.

- **Take snapshot:** the form proposes a name with the date and time of the host. **Include descendants** adds one per descendant in a single atomic command.
- **Properties:** **Edit** at the end of a row, or a double click on it, changes `compression`, `atime`, `recordsize`, `sync`, `quota` or `reservation`. Sizes accept units such as `1.5T`, and a record size has to be a power of two such as `1M`. `none` clears a limit and leaves a local `0`, not the default. From OpenZFS 2.4, filesystems also have default quotas for users and groups. Volumes offer only `compression`, `sync` and `reservation`. **Change properties** in the menu of the dataset takes several changes into one review; the commands run one by one and stop at the first failure. `sync=disabled` can lose writes that programs were told are safe. If descendants override a value, the form can drop those overrides. Zino refuses received or temporary values instead of guessing.
- **Existing files:** new compression or a new record size applies only to new data. The form offers to rewrite existing files, or to copy them to the new record size with `rsync`. During a copy, programs cannot write to the dataset, and the original stays as `NAME-old`. The task panel shows the work and can stop it ([ADR 0043](decisions/0043-work-on-existing-files.md)).
- **Create dataset:** enter one name, not a path. Presets propose values that **Advanced** lets you edit or clear; empty fields inherit. A volume needs a size and reserves pool space. With `--shares`, **Permissions and shares** also sets who may use the files of a new filesystem, and shares it over SMB or NFS after the same review. Apply runs these steps in turn and stops at the first failure. What is done stays, and the result names it. Changes to shares that wait in the draft have to be applied or discarded first. Everything else about a share is in its own form.
- **Mountpoint:** a filesystem inherits its path or gets one of its own, at creation or later from its properties. The path must be missing or an empty directory below directories that only root can change, and outside the directories of the system. Filesystems that inherit it move along. A program that still uses one of them, or a share by Zino, prevents the move.
- **Encryption:** **Encrypt with a new passphrase** on the creation form makes a separate encryption root, which then has **Load key**, **Unload key** and **Change key**. Enter a new passphrase twice at Apply, an existing one once. After every restart of the host the dataset stays locked until you load its key again. That also mounts the filesystems below that use the same key, unless `canmount` or the mountpoint keeps them unmounted, which the review says. To unload a key, unmount those below first; the refusal names the commands. A dataset with a local key file uses only that file, and its key is changed outside Zino ([ADR 0026](decisions/0026-encryption-key-input.md)). A busy filesystem stays unlocked. After a partial result check mount and key status first. Keep your own copy of the key; Zino cannot recover it.
- **Compare** a snapshot with a second one or with the mounted live filesystem. OpenZFS uses a temporary snapshot for the live comparison. The result gives the total and shows at most 1,000 entries within 256 KiB.
- **Restore a file:** enter its path from the top of the dataset, or the full path below its mountpoint. The copy goes into the same live directory, and its proposed name has the day of the snapshot. The helper verifies the copy before the name appears and never replaces an entry. It refuses symlinks, mount crossings, setuid or setgid files, files over 1 GiB and directories your account could not write to itself. A helper of the [service](decisions/0031-roles-in-serve.md) restores only with `--restore` after the datasets, and then in every directory of them. Extended attributes, ACLs and sparse regions are not preserved. The mode of a file with an ACL is reduced so that nobody gets more than the ACL allowed.
- **Clone:** enter the full name of a new dataset in the same grant. The clone keeps its origin snapshot from being removed. If `feature@livelist` is enabled on the pool, cloning activates it, which can prevent older OpenZFS versions from importing the pool for writing.
- **Destroy** and **Roll back:** type the full name before Apply. Only datasets without children can be destroyed, together with their snapshots. Several snapshots ticked in the list can be destroyed together after one review. Rollback discards later writes and lists the newer snapshots it removes, never clones. Datasets below keep their state. The grant root is exempt from both. Holds, dependent clones, deferred clone origins and replication bookmarks at risk block the operation. Avoid changes over SSH to the same datasets meanwhile.

### NFS exports

`--shares`, after the datasets, also allows exports of the granted filesystems, and who may use the files of these filesystems.

**Export over NFS** on the **Sharing** tab asks which hosts may write and which may only read. Saving puts the change into a draft for the host, and every page then offers its review. One change can leave the draft there, and **Discard** drops them all after a question. The review shows the lines that change and what else loading them does: exports that others saved become active, and unsaved ones end. After Apply, Zino compares what the server offers with the plan and restores the former file if they differ.

Zino writes only `/etc/exports.d/zino.exports`. The exports work without it, and refuse access while their filesystem is not mounted. After a change by hand, Zino shows the file but leaves it alone. Before clients may write, Zino sets `setuid=off` and `devices=off` on the filesystem and on those it offers below it, so that a program left there has no rights of another account on this host. **setuid, devices** in the form allows them, with a warning, for example for clients that boot from the export. An export with descendants needs a grant for every filesystem mounted below it. Other mounts there, such as a USB disk, and later ones are exported too, with their own values of both properties. A filesystem cannot be destroyed while Zino exports it. The draft ends with `serve`.

**Restart NFS server** on the **Shares** page restarts `nfs-server` after a review. That also releases a filesystem that the server keeps busy, for example when its key cannot be unloaded. It interrupts every NFS client: most go on within a second, those with NFS 4.0 can stand still for about two minutes. The review names those that are connected. No change to an export restarts the server.

Below the shares, the page lists the clients with NFS 4 that are connected, with address, version and the name they give themselves. Only root can read that, so it needs the helper. The kernel keeps no list of clients with NFS 3.

Above them stand the versions that the server offers and its number of threads, from 1 to 1024. **Edit** changes them in a draft of their own, which one review applies. At least one version stays on. Zino writes only `/etc/nfs.conf.d/zino.conf`, with all five values. They count only after a restart, so Apply restarts the server and then compares how it runs. If anything differs, it restores the former file and restarts again. If a file that is read later sets one of them to something else, Zino names it and refuses. After a change by hand, it leaves its file alone.

Zino never changes exports from other files or from `sharenfs`. **Take over** on the **Sharing** tab fills the form with such a share and shows which lines to remove or which command to run, and which options get lost. It saves only once the other definition is gone. The same works for SMB shares.

### SMB shares

The same grant covers SMB shares. Samba reads them only after one line at the end of `smb.conf`, which Zino never writes itself; the page shows the command. **Share over SMB** on the **Sharing** tab asks for a name and what each account and group may do. With **Adjust permissions**, it also proposes the permission of the top directory that these accounts lack; files that are there keep theirs. The share joins the same draft. Before anything changes, the helper lets Samba check its whole configuration with the new shares. Apply disconnects the clients of changed and removed shares, and the review names them. Zino writes only `/etc/samba/zino.conf`.

Three options are off until chosen:

- **shadow_copy2** shows snapshots to Windows as Previous Versions. Samba reads the time from their names, with one pattern per share, so the form offers the patterns in use. Every reader then also sees deleted files.
- **fruit** sets the options for macOS, which count for all shares of Zino together. A share can then be a Time Machine target with a size limit. Macs find it by themselves if `avahi-daemon` runs.
- **guest ok** lets guests in without a password. They may read, or also write. Every SMB account then gets in as well.

Samba keeps its own passwords. Zino changes only these, but Samba can carry a change over to Linux, see the warning below. `--smb-users` allows setting, disabling, enabling and removing them under **Accounts**.

This applies to every account for people on the host, not only to those of one dataset, and never to root or system accounts. Zino asks for the password with Apply and keeps it nowhere. An open connection outlives a disabled account and a new password.

> [!WARNING]
> With `unix password sync = yes` and a `passwd chat` that fits, whoever knows an SMB password can use `smbpasswd -r` to set the Linux password of that account. Zino therefore neither sets nor enables the SMB password of an account in a group such as `sudo` or `docker` while the sync is on. It does not know accounts that sudoers names directly. To prevent it for every account, put `unix password sync = no` into `[global]` of `/etc/samba/smb.conf`, in place of the existing line, and run `smbcontrol smbd reload-config`. Zino does not edit that file.
>
> Debian 13, Ubuntu 26.04 and Proxmox VE 9 turn the sync on, but with their own `passwd chat` Samba refused the change. It went through once that line was corrected or removed.

### Access to files

A share says who may connect, the files say who may read and write. **Owner and permissions** on the **Sharing** tab changes the top directory of a filesystem: its owner, its group and everyone else, and an entry of their own for further accounts and groups. New files and directories get the same entries, existing ones keep theirs. **Apply to existing files** changes them too, in the background and after an optional snapshot. It keeps their owners, makes no file executable and leaves links and mounted filesystems below alone.

Such entries are POSIX ACLs. OpenZFS applies them only with `acltype=posix`, so the review includes that property and names the filesystems below that inherit it.

### Accounts and groups

**Accounts** below **Shares** lists the accounts for people, their groups and who can sign in over SMB. `--accounts` also allows creating accounts and groups and changing who is in a group.

A new account has no password and no login shell, so it can only own files and use shares. Zino never deletes an account or a group, because its number would go to the next one together with its files. It refuses everything below UID or GID 1000, the private group of another account, and group names such as `admin` or `docker` that other software trusts like root. It cannot know which other groups you gave such rights yourself.

### Schedules

`--schedules`, after all options about datasets, allows changing when any pool is scrubbed and trimmed and its disks test themselves. It needs no dataset:

```sh
sudo /usr/local/bin/zino helper --schedules
```

**Add schedule** on the pool page and under **Schedules**, or the row of an existing schedule, then switches the timers that OpenZFS installs, such as `zfs-scrub-monthly@tank.timer`, on or off and sets their time. If Debian's cron job covers the pool, the same step sets the pool property that takes it out, and can give it back later. The cron file stays as it is. The new schedule starts before the former one ends, so a failure leaves two schedules rather than none; choosing the same again finishes the rest.

The time is a calendar expression of systemd, such as `Sat 03:00` or `*-*-01 02:30`; `man systemd.time` explains all of them. A list fills in common ones, `weekly` and `monthly` are the dates of OpenZFS, and `off` ends the schedule. The form shows the next runs, each up to an hour later as OpenZFS spreads them. Any other time goes into one file, `/etc/systemd/system/zfs-scrub-monthly@tank.timer.d/zino.conf`. Zino removes it when it is no longer needed, and leaves it alone once you change it by hand.

A timer that was on before remembers it. If a date has passed since, the first run starts within an hour, and the review says so. The timers belong to systemd and go on without Zino.

**Short self-test** and **Long self-test** appear with `smartmontools` installed. Each is a schedule of its own for every disk of the pool that can test itself, with a time like the one of a scrub. Without another choice the short one runs on Mondays and the long one on the 15th of the month. A disk does one test at a time, so the form warns if a short test can begin while a long one runs. For each of the two Zino writes a service and a timer `zino-selftest-*` to `/etc/systemd/system` and removes them with the last disk that has this test. Another time adds one `zino.conf` for each disk, such as `/etc/systemd/system/zino-selftest-long@DISK.timer.d/zino.conf`. Zino replaces none of these files after a change by hand. Without Zino, `systemctl list-timers 'zino-selftest-*'` lists the tests and `systemctl disable --now` with such a name ends one.

A new disk does not join by itself, and a disk that is gone stays listed until you turn its tests off. systemd only knows whether a test started. Its result stands on the page of the disk, and a failed one also under **Schedules**. If `smartd` plans tests as well, both run; Zino says so and leaves `/etc/smartd.conf` alone.

**Snapshots** appear in the tab **Schedules** of a dataset and under **Schedules** once sanoid is installed. Changing them also needs a `--datasets` grant for the dataset, because a schedule deletes old snapshots without asking again:

```sh
sudo /usr/local/bin/zino helper --datasets tank/media --schedules
```

The field **Keep** takes counts such as `24h 30d 12m`: hourly, daily, weekly (`w`), monthly and yearly (`y`) snapshots, or `off`. sanoid deletes by name, so every snapshot from `autosnap` to a kind such as `_daily` counts, whoever made it, and all others stay. The review names those that the next run deletes. It asks for the name of the dataset if there are any or if a count goes down. One with a hold or a clone stays. `off` leaves the snapshots alone.

Zino writes `/etc/sanoid/zino/sanoid.conf` and the units `zino-snapshots.*` in `/etc/systemd/system`, and leaves them alone after a change by hand. `/etc/sanoid/sanoid.conf` stays as it is; if it covers the same dataset, the shorter retention wins, and Zino says so. **Schedules** shows a policy as failed if a snapshot is missing an hour after it was due. Everything goes on without Zino until you run `systemctl disable --now zino-snapshots.timer`.

### Upgrade a pool

A pool keeps the features that it was created with. Its page lists those that the installed OpenZFS also supports, and leaves out what its property `compatibility` excludes. `--pool-upgrade`, after `--schedules` and once for each pool, allows enabling them:

```sh
sudo /usr/local/bin/zino helper --pool-upgrade tank
```

> [!WARNING]
> A feature can never be turned off again. Older releases of OpenZFS can then no longer import the pool, and a boot loader may no longer read it.

**More → Upgrade pool** names every feature with its release, those that are active at once and the oldest release that can still import the pool. The releases come from the files in `/usr/share/zfs/compatibility.d`; what they do not name is unknown. **Apply** needs the name of the pool and runs `zpool upgrade tank`. To limit an upgrade, set `compatibility` first: Zino never changes it. Ubuntu's `zpool` never upgrades a pool named `bpool`; Zino then says that nothing is enabled. A suspended pool has to be back first. The other way round, a pool that lacks features works on as before, so Zino never recommends an upgrade.

### Parameters of the ZFS module

**Host** shows every parameter of the ZFS module, also without a helper. `--module-parameters`, after all other options, allows changing them:

```sh
sudo /usr/local/bin/zino helper --datasets tank/media --module-parameters
```

> [!WARNING]
> A wrong value can slow the host down or keep it from starting. The [threat model](THREAT-MODEL.md#what-each-grant-gives-away) says what this option gives away.

**Edit** at the end of a row, or a double click on it, turns the running value into a field: Enter saves it in the draft, Escape goes back. The limits of the ARC take a size or a share of the memory. **Review** then shows all changes of the draft, and × takes one out.

The running module gets each value first. Only if it takes all of them, Zino saves them in `/etc/modprobe.d/zino.conf`; otherwise the former values return. **Reset** takes Zino's line away, and what counts without it returns with the next restart. A parameter that cannot change while the module is loaded is only saved, so a mistake shows at the next start. If ZFS does not load with a saved value, see [when ZFS does not start](INSTALL.md#when-zfs-does-not-start). `spa_config_path` is never changed. A word such as `sse2` for `zfs_vdev_raidz_impl`, which works now but would keep ZFS from loading at the next start, is named but not offered.

On a host that starts from ZFS, Zino only shows the parameters for now, because a change there also needs a new boot image.

Zino never enables a pool feature. `zino plan` covers scrub, TRIM, snapshots, `set` and `inherit`; everything else is browser-only.

## Settings of Zino

Two files with the same format say how Zino looks. Both are optional:

- `/etc/zino/config.toml` holds the defaults of the host, also for the sign-in page. Zino never writes it.
- `~/.config/zino/config.toml` holds what one person chose. Each key in it counts before that of the host.

```toml
[appearance]
theme = "nord"
text_size = "large" # small, normal, large or larger

[host]
favorites = ["zfs_arc_max", "zfs_txg_timeout"]
```

The **Settings** page changes the theme and the text size, and the star at a parameter on the **Host** page the favorites. Zino writes only the changed key, with the rights of that person, and keeps comments and everything else in the file. It also saves for people who may only look, but not with `--read-only`. If the file changed since the page was read, nothing is saved. A line that Zino does not understand does not count, and the page names it. Changes by hand count with the next page.

People who sign in through an identity provider have no home here. Zino keeps their settings below `/var/lib/zino/people/`, and the **Settings** page shows the path.

The port and what the helper may change are not here but in [`/etc/default/zino`](INSTALL.md#allow-changes).

## Sign in through an identity provider

The tables `sign_in` and `oidc` in `/etc/zino/config.toml` say who signs in to the installed service. See [how to set it up](INSTALL.md#sign-in-through-an-identity-provider).

```text
zino auth test [FILE]
```

It checks the settings before the service uses them: every line, whether each provider answers, and whether it accepts the client and its secret. It changes nothing and ends with 1 if something is wrong.

## Check a host from a terminal

```text
$ zino tasks follow
Tasks observed 2026-12-19T20:45:02Z

scrub-5381206763181087289-1797626685
  pool       tank
  kind       scrub
  state      running
  origin     external
  ...
2026-12-19T20:45:10Z  scrub-5381206763181087289-1797626685  running -> paused
```

`status`, `tasks`, `support` and `plan` read the host under your own account ([ADR 0019](decisions/0019-local-monitoring-cli.md)), without `serve` or a sign-in, and refuse root. They change nothing. Task IDs match the browser and API. Host text is escaped, and diagnostics go to stderr.

`tasks` adds up to 20 recent journal entries if the account may read them. Treat them as context, not as a complete log. `follow` samples every 2 seconds during work and every 10 seconds otherwise. Interrupting it leaves the work running.

`plan` prints the same review as the browser and refuses the same inputs with the same reasons. It cannot tell which helper runs, so it names the grant that Apply would need. Applying from the terminal is a [later candidate](../ROADMAP.md#later-candidates--retain-do-not-schedule-yet).

### Report a problem

```sh
runuser -u zino -- zino support > report.txt
```

`zino support` prints one text for a bug report: versions, units, the options of the services, pools with their errors, numbers of datasets and shares, how long each command took, and the last lines of the log of Zino. It works while the services are stopped or do not start, and sends nothing. The account `zino` of the package may read the log; under another account that part is missing.

Names of pools, datasets, accounts, shares, disks and hosts become placeholders such as `pool1/data3`, the same one everywhere. `--names` keeps them. In the log, everything that looks like a path, a dataset or an address is replaced too, but a single word that is no longer the name of anything stays. Read the log before you show it to anybody, or leave it out with `--no-log`.

| Exit | Meaning                                                                                                                                  |
| ---- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| 0    | The reading succeeded, also for an empty or degraded host. `follow` also exits 0 on Ctrl-C, SIGTERM or a closed pipe.                    |
| 1    | A pool or task reading failed, root ran the command or output could not be written. A failed reading of `support` is part of its report. |
| 2    | Unknown command or options, checked before any query.                                                                                    |
| 3    | `plan` only: the change is not possible now. The reason goes to stderr, the observed state to stdout.                                    |
