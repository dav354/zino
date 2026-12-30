# Design

## Measured

On 2026-12-25 and 26 in disposable guests, by moving their clocks forward: Debian 13 (systemd 257, OpenZFS 2.3.9, sanoid 2.2.0, smartmontools 7.4), the same with the kernel and packages of Proxmox VE 9 (OpenZFS 2.4.4, smartmontools 7.5) and Ubuntu 26.04 (systemd 259, OpenZFS 2.4.1, sanoid 2.3.0, smartmontools 7.5). Unless a row names a system, all of them agree:

| Finding                                                                                                                                                                                                                     | Consequence                                                                                                                   |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| sanoid exits 0 when a snapshot or a deletion fails, for example on a missing dataset. Only an unreadable configuration makes it fail.                                                                                       | The unit's result proves nothing. Zino looks at the newest snapshot.                                                          |
| `smartctl -t` exits 0 on an NVMe drive without self-tests, and with an error on such a SCSI disk and on a missing disk.                                                                                                     | The result comes from the disk's own log, which the page of a disk already reads.                                             |
| sanoid deletes by name alone: every snapshot that starts with `autosnap_` and ends in a kind such as `_daily`, no matter who made it. `by-hand`, `backup_daily` and `zfs-auto-snap_daily-2026` stayed for 40 days.          | The review lists the snapshots with such a name that already exist.                                                           |
| A count of 0 deletes all snapshots of that kind at the next run. With sanoid 2.3.0 the newest one stayed on two child datasets; the cause is not clear.                                                                     | The review says so.                                                                                                           |
| Any snapshot with such a name counts as taken: beside a fresh `autosnap_by-hand_daily` the first daily one was left out.                                                                                                    | The review lists these names anyway.                                                                                          |
| sanoid trusts its cache of snapshots. After a dataset was destroyed and created again, 2.2.0 took none of the due snapshots, even with `--force-update`, and 2.3.0 took the hourly one only with it.                        | Zino clears the cache of its instance with every change of a policy. Otherwise the check for overdue snapshots shows the gap. |
| Names are in UTC also on a host in another time zone.                                                                                                                                                                       | As decided.                                                                                                                   |
| `sanoid --readonly` with its own directories prints what it would take and delete, and changes nothing.                                                                                                                     | sanoid itself answers the preview and checks the file.                                                                        |
| Held and cloned snapshots stay, and the rest is still pruned. A new child dataset is included without a change.                                                                                                             | Nothing to add.                                                                                                               |
| The package enables `sanoid.timer`. Without `/etc/sanoid/sanoid.conf` its service is skipped. A second instance with its own directories runs beside it.                                                                    | The package's units stay as they are.                                                                                         |
| If both run in the same second for one dataset, they choose the same name. One reports a critical error although the snapshot exists. The packaged instance with a shorter retention deleted what ours should keep.         | Zino's timer runs five minutes after the packaged one. The warning names the shorter retention.                               |
| `zfs-auto-snapshot` is packaged only for Ubuntu. It includes every dataset by default, and neither tool touches the snapshots of the other.                                                                                 | The warning says that both take snapshots.                                                                                    |
| `recursive = zfs` takes the snapshots of a whole subtree with one command. Dataset names with spaces work.                                                                                                                  | One moment for a dataset and its children.                                                                                    |
| A timer that is enabled for the first time waits for its next date. One that was off for longer than its interval, or whose date passed while the host was off, starts within the hour. Each restart draws that delay anew. | The review shows the first run, and the page the time that systemd currently names.                                           |
| After a restart systemd reports `Result=success` for a unit that failed before it. A unit that succeeded and that no timer holds is forgotten as soon as it ends, and then also reads `ConditionResult=no`.                 | A result counts only with a start time, and a skipped run only with `ConditionTimestamp`.                                     |
| The scrub template does not find a pool with a space in its name, and fails for one that is not imported.                                                                                                                   | No timer for such a name; a missing pool shows as failed.                                                                     |
| `org.debian:periodic-scrub=disable` stops Debian's cron job for that pool.                                                                                                                                                  | As ADR 0006 expects.                                                                                                          |
| An account without extra groups reads calendar, last and next run and result with `systemctl show`.                                                                                                                         | `serve` reads schedules without the helper.                                                                                   |
| `systemctl show` prints the last and next run of a timer as local time even with `--timestamp=unix`, and with a pattern it leaves out inactive units unless told `--all`.                                                   | The two times come from `systemctl list-timers --output=json`, in microseconds.                                               |

The cron job and its scripts read and behaved the same on all of them.

**Open:** a long self-test and one on an NVMe drive that supports it need a fixture from real hardware. An installed Proxmox VE was not available; the kernel, ZFS and sanoid packages are the same there, so [`schedules-probe.sh`](../../../tests/vm/schedules-probe.sh) only has to confirm it.

## Files

| Path                                                                    | Content                                                                                                      | Written                                                                                       |
| ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------- |
| None: `zfs-scrub-{weekly,monthly}@POOL.timer` and TRIM                  | Templates of OpenZFS; Zino only enables and disables them                                                    | –                                                                                             |
| `/etc/systemd/system/zfs-{scrub,trim}-monthly@POOL.timer.d/zino.conf`   | The time of a pool that neither packaged timer has                                                           | with that time, removed with the next packaged time or Off                                    |
| `/etc/sanoid/zino/sanoid.conf`                                          | One section per scheduled dataset, with every count spelled out                                              | with each change of a policy                                                                  |
| `/etc/systemd/system/zino-snapshots.{service,timer}`                    | Runs `/usr/sbin/sanoid --configdir /etc/sanoid/zino` every 15 minutes, five minutes after the packaged timer | with the first policy, removed with the last                                                  |
| `/etc/systemd/system/zino-selftest-{short,long}@.{service,timer}`       | Runs `/usr/sbin/smartctl -t short` or `long` on `/dev/disk/by-id/%I`                                         | two with the first short and two with the first long test, removed with the last of that kind |
| `/etc/systemd/system/zino-selftest-{short,long}@DISK.timer.d/zino.conf` | The time of a test that the unit file does not have                                                          | with that time, removed with the usual one or Off                                             |

None of them calls Zino. They belong to the host, not to the package, so removal and purge leave them. Each file names its origin in the first line. The unit files have fixed contents: a file that differs from what Zino would write was changed by hand, and Zino then shows it and refuses to replace it, as with [shares](../../../docs/decisions/0005-native-configuration-dropins.md). A drop-in by the operator is respected, and its calendar is the one shown.

The snapshot service has its own cache and run directories and the environment `TZ=UTC`, like the packaged one.

## Writing

The helper takes typed requests, never a unit name, path or command. The only free text is the time of a timer:

- **Pool timer:** pool with GUID, scrub or TRIM, and off, cron or a [time](#free-times-for-scrub-and-trim). The new timer is enabled before the old one is disabled. The name of the pool may only have letters, digits, `_`, `-`, `.` and `:`, because the service of OpenZFS puts it into `sh -c` without quotes.
- **Self-tests:** pool, the GUIDs of its disks, short or long, and off or a time. The helper finds the stable path itself, as for [SMART data](../../../docs/decisions/0041-smart-through-the-helper.md).
- **Snapshots:** dataset with GUID, the five counts up to 1000 each, with or without everything below. Its name may only have letters, digits, `_`, `-`, `.`, `:` and `/`, and must not begin with `template`. For the children sanoid puts the name into a shell command without quotes, so with a space it would take their snapshots and never delete them, and it passes over each section that begins with `template`. The children themselves may have any name, also one created later: sanoid hands their names to `zfs` without a shell. The helper writes the new file to a private directory, lets `sanoid --readonly` read it, replaces the real one, clears the cache of this instance with `systemctl clean --what=cache` and enables the timer.

### Self-tests

- **Names:** systemd turns every `-` of an instance into `/`, so the helper escapes the name below `/dev/disk/by-id` as `systemd-escape` does. It accepts only `A-Z a-z 0-9 . _ : + = @ -` and leaves out a disk with another name, with that reason.
- **Times:** [as for scrub and TRIM](#free-times-for-scrub-and-trim), with one drop-in for each timer that needs one. A single drop-in for the template would be simpler, but it holds for every disk of the host, so two pools could not have different times. systemd knows no unit between the template and the instance, and a template for each pool would give a disk another unit whenever it changes its pool. The usual dates stand in the unit files and need no drop-in.
- **Two schedules:** the short and the long test of a pool each have an entry in the menu, a row, a form and a plan of their own, like scrub and TRIM. A plan reads, writes and removes only the service, the timer and the drop-ins of its test. Both take the same name for a disk, unless one of them already has another.
- **Tests that meet:** a disk does one test at a time. The form compares the next 60 dates of the typed time with those that the other test of these disks has now, and warns if a short test can begin from two hours before the date of a long one until two days and six hours after it.
- **Drop-ins of others:** Zino's file comes after `override.conf` and wins. As long as the unit files are missing, systemd shows no drop-in of an instance. If one then changes the usual date, the first change is refused and taken back; with a time of its own it works.
- **Order:** files and drop-ins, `daemon-reload`, then one `enable --now` for all disks that are off. A timer that runs takes a new time without it. Off is one `disable --now`, one `reset-failed`, then the drop-ins, then the two unit files if no other disk has this test, then `daemon-reload`. The files go last, because a timer without its file stays behind as failed. `daemon-reload` runs with every "on", since a helper killed after the files cannot have done it.
- **One reading** follows each command and covers all disks. Only disks whose timers are not on are taken back, with their drop-ins; the others stay on. A file is taken back only if no disk uses it.
- **Time:** 20 seconds as in [ADR 0006](../../../docs/decisions/0006-systemd-task-management.md). After that no further step starts, except taking back a disk.
- **Left over:** a file or a drop-in without a timer, a timer that runs but is not enabled, and a failed service. The form names them, and "off" for the pool or the disk removes them. A failed test in the log of a disk shows only at the test of its kind.
- **Later versions:** the code lists every text that a release of Zino has written for each unit file. A listed text is Zino's own, any other was changed by hand. A release that changes a unit adds the new text and keeps the former ones. An older text is replaced only by a reviewed change that names the file, never silently.
- **Which disks:** those that say they can test themselves, and those that do not say it, such as a sleeping or a SAS disk, with a note. smartctl 7.4 has no field for it on an NVMe drive, but shows the log of the tests only if the drive has them.
- **Exit code:** in the source of smartctl 7.5, `-t` alone never sets bits 3 to 7, so earlier errors of a disk do not count. Bit 2 means that the test did not start. The units therefore need no `SuccessExitStatus`, and a success only says that the test started.

As elsewhere the helper builds the plan again from its own reading and refuses a stale one. It then reads back what systemd and the file say. If that differs, it restores the file and reports it.

The unit files run as root without Zino: absolute paths, no shell, nothing from a request but the time in a drop-in, and as much hardening as their program tolerates in a guest. `systemctl daemon-reload` follows each written or removed unit file, also after an undo. If the helper is killed in between, the next reading shows what is there, and the same request finishes or removes it.

**Leaving cron:** first enable the timer and read it back, then set `org.debian:periodic-scrub=disable` on the root dataset of the pool. If the second step fails the pool is scrubbed twice, never not at all. Going back works in the reverse order. A timer that was used before leaves a stamp in `/var/lib/systemd/timers`. If its date has passed, switching it on starts a run within the hour. The review says so, also after a return from cron. Turning off a timer while cron is disabled for the pool leaves it without scrubs, which the review says.

Whether the cron file has the job and whether cron runs are two facts. The property is set whenever the file has the job and the property allows it, so that a stopped cron does not come back to the pool. Only the return to cron needs the running service.

An operator may have replaced a template or changed its calendar. The review then shows the real calendar and its files, and a change of either makes the plan stale. A masked or missing timer is refused before anything runs.

Without a value Debian's script trims a pool only if all its disks are NVMe. Zino says so instead of deciding it.

## Free times for scrub and TRIM

The form has one text field for a calendar expression of systemd. A list of presets only fills it, and `off` and `cron` are words of the same field, so that it also works without scripts. Cron syntax gets an error with an example and is not translated.

**The timer.** The packaged timers stay the timers. If a time is what the weekly or the monthly one has, Zino switches that one on and writes nothing. Otherwise the monthly timer of the pool carries the time in one drop-in, whatever the time is. One fixed place means at most one file for each pool and job. If the file gets lost, the pool falls back to a scrub every month, as with Debian's cron job, and not to one every week. The packaged delay of up to an hour stays, and the page says so.

**The file** has a first line with its origin, then `[Timer]`, an empty `OnCalendar=` that takes the packaged date away, and the new one in the full form of systemd. It counts as Zino's only if it is exactly what Zino would write for its date, in a regular file and a directory that only root can change. Everything else was changed by hand: the form shows it, Off and packaged times leave it alone, and a time that would need the file is refused. Names of units and directories hold the name of the pool as it is. The characters allowed above are all valid there, and an escaped name would reach `zpool` escaped.

**The check.** Zino first allows only one line of up to 128 letters, digits, spaces and `* - , . : / ~ _ +`. That leaves out `%`, `\`, `=`, `#` and line breaks, so a text can neither become another setting nor a specifier. Then `systemd-analyze calendar` decides. `serve` shows its full form and the next three dates while someone types and in the review. The helper asks again as root, and refuses a time that is not in the full form or never comes. Runs less than two days apart and times that end get a warning only.

**The steps.** Writing or removing the file and `systemctl daemon-reload` are one step, since systemd notices either only then. A running timer takes the new date without a restart. For the monthly timer the file comes before the switch, for the weekly one the old file goes last. Until the former schedule was touched, a failure takes everything back, including the file. If the helper is killed between file and reload, the page still shows what systemd does, and the next request reads the file, compares it with what systemd has loaded and finishes or removes it. An unfinished copy or an empty directory goes with the next change too.

## Grant

`--schedules` is one more option in `HELPER_OPTIONS`. It stands after all options for datasets. It allows timers and self-tests for every pool, since scrub and TRIM need no grant either, and the two `org.debian:periodic-*` properties on root datasets. A snapshot policy also needs a `--datasets` grant that covers the dataset, because retention destroys snapshots. A grant counts when a schedule is changed: a schedule keeps running after it is withdrawn.

## What a run shows

| State                                   | When                                                                                                                                                                                                                                           |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **OK**                                  | Scrub and TRIM: the unit succeeded, has a start time, and the pool records the same scan as finished without errors. Self-test: the disk's log says so. Snapshots: the newest of each kind is young enough.                                    |
| **Failed**                              | The unit failed, the disk's log names an error, or a snapshot is overdue. The reason comes from the journal.                                                                                                                                   |
| **Paused**, **cancelled**, **N errors** | `zpool scrub -w` ends well in all three cases, so the last scan of the pool decides.                                                                                                                                                           |
| **Late**                                | The host was off or the pool not imported. The timer catches up at the next start; until then the page shows the date missed.                                                                                                                  |
| **Skipped**                             | systemd did not start the unit, for example a scrub on battery power.                                                                                                                                                                          |
| **Unknown**                             | After a reboot systemd forgets results and calls every unit successful. Without journal access Zino says so instead of assuming success. The same if a later scan replaced the result in the pool, or if the other timer of the pool ran last. |

A snapshot is overdue one hour after its kind was due. A dataset created since then is not.

## Times

Scrub, TRIM and self-tests follow the time zone of the host, as the templates do: Mondays or the first of the month, at midnight plus up to an hour. Long self-tests usually run on the 15th, so that they do not meet a monthly scrub, and spread over six hours; short ones leave out the days after. All timers are persistent.

Snapshots use UTC, in their names and for when a day ends. Names then stay unique when the clock is set back, and match the packaged sanoid and what Samba expects for Previous Versions. Pages show local time. One share can show only one kind, such as daily, because Samba takes one name pattern per share.

## Schedules of others

- Debian's cron job, for each pool that its property and state do not exclude, as long as cron runs.
- Any timer that starts `zfs-scrub@POOL` or `zfs-trim@POOL`, whatever its name.
- `/etc/sanoid/sanoid.conf`, by its sections and `recursive`, with the counts resolved in the order of sanoid's own `init`: packaged defaults, `template_default`, the templates in their order, the section. `recursive` in a template and a comment after a value do not count as one would expect. If anything in the file is unusual, Zino names the file instead of the counts.
- For a scrub or TRIM by cron the last run is the one that the pool records, whoever started it.
- `zfs-auto-snapshot`, by its cron files and `com.sun:auto-snapshot`, also with the label of a job.
- `smartd`, if it runs and a line of `/etc/smartd.conf` up to the first `DEVICESCAN` has `-s`; it ignores the rest. Zino shows the line, does not match it to disks and never changes it. The form and the review of self-tests name it, because both would then run.

They appear as **External** with their source and without controls. A second schedule for the same work is allowed after a warning that names both. For two instances of sanoid the warning is stronger, as measured: both delete each other's snapshots, so the shorter retention wins. Jobs in other scripts stay invisible, and the page does not claim otherwise.

Two policies of Zino cannot overlap, because the file could not express it: a dataset below a recursive policy shows where its schedule comes from and links there.

## When something disappears

- **Another dataset under the name:** a policy counts by name. If the GUID differs after a rename or an import, Zino shows that and does not call the policy fine.
- **Dataset destroyed or renamed elsewhere:** its policy stays, marked **Dataset missing**, with a button to remove it. Until then sanoid logs an error every 15 minutes and carries on with the others. The review for destroying a dataset names its policy.
- **Pool exported or destroyed:** its timers stay, because a pool may return, and show **Pool not imported**.
- **Disk replaced:** the old self-test is marked **Disk missing**, the new disk **off** in the form. Nothing is transferred silently.
- **sanoid or `smartmontools` removed:** the units fail natively, and Zino keeps showing them.
- **Policy removed:** its snapshots stay and nothing deletes them any more. The review gives their number.
- **Zino removed:** every schedule goes on, and sanoid also goes on deleting old `autosnap_*` snapshots. The review of a policy and the installation guide say so and name the commands that end each schedule.

## Deletion

The form has one text field, such as `24h 30d 12m`: a count and `h`, `d`, `w`, `m` or `y` for hourly, daily, weekly, monthly and yearly, in any order. Presets only fill it. `m` means months, since nothing here counts in minutes. The page shows the counts in words, the age of the oldest snapshot and the number for the whole subtree. The request to the helper holds the five counts, never the text.

Retention deletes again and again without anybody confirming it. The review of a policy names the existing `autosnap_*` snapshots that its first run would delete, with their holds and clones. A change that lowers a count is destructive and needs the same confirmation as deleting snapshots elsewhere.

## Interface

Schedules sit [where the interaction design puts them](../../../docs/UX.md): scrub, TRIM and self-tests on the pool page, snapshots in the tab **Schedules** of a dataset, and all of them in the tree entry **Schedules**. Each row has what, interval, source, last run, next run and state. One menu, **Add schedule**, holds the kinds that work, and the page of all schedules asks for the pool first, since the choices depend on it. An existing schedule changes from its row. Snapshots appear only with sanoid installed, self-tests only with `smartmontools`. A new policy starts with 24 hourly, 30 daily and 3 monthly snapshots in the form.

## Alternatives

- **`smartd` for self-tests** knows its own schedule, but only in `smartd.conf`, which belongs to the operator, and it does not run in virtual machines on Debian.
- **`sanoid --monitor-snapshots` as a last step** would make the unit fail natively, but it also reports every new child dataset until its first daily snapshot.
- **A timer of Zino's own** for a free time would add a unit that starts the service of OpenZFS, and with it a third place to look for the schedule of a pool.
- **The weekly timer for weekly times** and the monthly one for the rest would move a file between two places with each change.
