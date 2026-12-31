## ADDED Requirements

### Requirement: Schedules without Zino

Schedules set in Zino SHALL be native systemd timers that call native tools, keep running while Zino is stopped and stay after its removal.

#### Scenario: Package purged

- **WHEN** the package is purged, the host reboots and the next date passes
- **THEN** scrub, TRIM, snapshots with retention and self-tests run as scheduled

#### Scenario: Host was off

- **WHEN** a date passes while the host is off
- **THEN** the run is made up for after the next start

### Requirement: Scrub and TRIM per pool

The explorer SHALL set scrub and TRIM of a pool to off or to a time in the calendar syntax of systemd, through a reviewed plan that names the timer, the first run and the next dates. It SHALL offer TRIM only where a device supports it.

#### Scenario: Monthly scrub

- **WHEN** an operator chooses monthly for `tank` and applies the plan
- **THEN** `zfs-scrub-monthly@tank.timer` is enabled, no scrub timer of another interval is, and the page shows the next run

#### Scenario: First run is overdue

- **WHEN** the timer was off for longer than its interval
- **THEN** the review says that the first run starts within an hour

#### Scenario: Pool name with a space

- **WHEN** the native template cannot name the pool
- **THEN** the page says why it offers no timer

#### Scenario: Pool name with another character

- **WHEN** the name of the pool has anything but letters, digits, `_`, `-`, `.` and `:`
- **THEN** the helper refuses a timer for it

#### Scenario: Changed template

- **WHEN** a drop-in or a file in `/etc` changes the calendar of the chosen timer
- **THEN** the review shows that calendar and the file, and a change of it after the review makes the plan stale

#### Scenario: Masked timer

- **WHEN** the chosen timer is masked or OpenZFS did not install it
- **THEN** the review is refused with that reason and nothing runs

#### Scenario: Running scrub

- **WHEN** the timer is turned off while its scrub runs
- **THEN** the scrub goes on

#### Scenario: Pool without TRIM

- **WHEN** no disk of a pool supports TRIM
- **THEN** the menu **Add schedule** still names it, without a link and with that reason

#### Scenario: Nothing scrubs the pool

- **WHEN** an operator adds a scrub for a pool without any
- **THEN** the form starts with the monthly time and says that it is a suggestion

#### Scenario: Unclear state

- **WHEN** two schedules work on the pool, or a timer is half on
- **THEN** the form says so and chooses nothing

#### Scenario: Free time

- **WHEN** an operator enters `Sat 03:00` for `tank`
- **THEN** the page shows `Sat *-*-* 03:00:00` and the next dates before the review and in it, and Apply gives this time to `zfs-scrub-monthly@tank.timer` through one drop-in

#### Scenario: Packaged time again

- **WHEN** a pool with a free time gets a packaged one or Off
- **THEN** Zino removes its own file and no other

#### Scenario: Not a time

- **WHEN** the text is a line for cron, a time that systemd cannot parse or one that never comes
- **THEN** the form says which, keeps the text and nothing is planned

#### Scenario: Unusual time

- **WHEN** the dates of a time lie less than two days apart, or end
- **THEN** the page warns, and the operator may continue

#### Scenario: Killed between file and reload

- **WHEN** the helper dies after it wrote the file and before systemd read it
- **THEN** the same request again finishes the change, and any other removes the file

#### Scenario: Drop-in changed by hand

- **WHEN** someone edited Zino's drop-in for a pool
- **THEN** the form shows that, the file stays, and a time that would need it is refused

### Requirement: Move a pool from cron

The explorer SHALL show Debian's cron job as the schedule of each pool it covers and offer to replace it with a timer, without editing the cron file.

#### Scenario: Taken over

- **WHEN** the operator chooses a scrub timer for a pool that cron scrubs
- **THEN** the plan enables the timer first and then sets `org.debian:periodic-scrub=disable` on that pool, and other pools stay with cron

#### Scenario: Second step fails

- **WHEN** the property cannot be set
- **THEN** the timer stays enabled and the result says that cron still scrubs the pool as well

#### Scenario: Timer turned off later

- **WHEN** the operator turns off the timer of a pool that cron skips
- **THEN** the review says that nothing scrubs it any more and offers to return it to cron

#### Scenario: Stopped cron

- **WHEN** scrubs of a pool are turned off while cron is stopped, and cron starts again
- **THEN** cron leaves the pool alone

### Requirement: Snapshots with retention

With sanoid installed, the explorer SHALL set for a dataset, optionally with everything below it, how many hourly, daily, weekly, monthly and yearly snapshots to keep.

#### Scenario: New policy

- **WHEN** an operator keeps 24 hourly and 30 daily snapshots of `tank/media` with everything below
- **THEN** both kinds appear on all its datasets at the next run, and a dataset created later is included

#### Scenario: Retention as text

- **WHEN** the operator types `24h 30d 12m`
- **THEN** the form shows 24 hourly, 30 daily and 12 monthly snapshots and how far back they reach, and every kind that is not named counts as 0

#### Scenario: Text that is not clear

- **WHEN** the text names a kind twice, an unknown letter or a count above 1000
- **THEN** the field names the part that is wrong and nothing is planned

#### Scenario: Time in the names

- **WHEN** the host uses another time zone than UTC
- **THEN** the names of the snapshots hold the time in UTC, and the page shows local time

#### Scenario: Older snapshots expire

- **WHEN** more snapshots of a kind exist than the policy keeps and they are older than it covers
- **THEN** the excess ones are deleted, oldest first

#### Scenario: Refused configuration

- **WHEN** sanoid does not accept the new file
- **THEN** the former file and timer stay in force and the result says so

#### Scenario: Name that sanoid gets wrong

- **WHEN** the operator adds a policy for `tank/my data` or for a pool whose name begins with `template`
- **THEN** it is refused with the reason, while a recursive policy on `tank` includes `tank/my data`

#### Scenario: sanoid missing

- **WHEN** sanoid is not installed and no policy exists
- **THEN** no page offers scheduled snapshots

### Requirement: Retention spares other snapshots

A policy SHALL delete only snapshots with the names that sanoid gives, and the review SHALL list existing ones of that name before they fall under it.

#### Scenario: Manual snapshot

- **WHEN** a dataset with a policy has the snapshots `before-upgrade`, `backup_daily` and one by `zfs-auto-snapshot`, all older than the policy keeps
- **THEN** all three stay

#### Scenario: Earlier sanoid snapshots

- **WHEN** a dataset already has snapshots named like those of sanoid
- **THEN** the review lists them, names those that the next run would delete, and asks for the same confirmation as deleting them

#### Scenario: A kind set to zero

- **WHEN** the operator lowers daily from 30 to 0
- **THEN** the review lists every daily snapshot as deleted at the next run

#### Scenario: Held or cloned

- **WHEN** a snapshot due for deletion has a hold or a clone
- **THEN** it stays, and the others are still deleted

#### Scenario: A count is lowered

- **WHEN** the operator lowers a count
- **THEN** the change needs the same confirmation as deleting snapshots

#### Scenario: Policy removed

- **WHEN** the operator removes a policy
- **THEN** its snapshots stay, and the review says how many

### Requirement: Self-tests

With `smartmontools` installed, the explorer SHALL schedule a short and a long self-test for the disks of a pool, each switched on, changed and ended by itself and at any time that systemd takes, and show the result that the disk itself recorded. Without another choice the short one runs every week and the long one every month.

#### Scenario: Two pools with different times

- **WHEN** the disks of `tank` get a time of their own for the long test and those of `backup` keep the dates of the unit files
- **THEN** each disk of `tank` has one drop-in for its long timer, those of `backup` have none, and a change or the end of one schedule leaves the other as it is

#### Scenario: Time of a test

- **WHEN** a time is refused, or Zino's drop-in for a timer was changed by hand
- **THEN** the rules for a [free time](#requirement-scrub-and-trim-per-pool) of a pool hold here too

#### Scenario: Tests that can meet

- **WHEN** the typed time lets a short test begin while a long one runs, with the time that the other test has now
- **THEN** the form and the review warn, and the operator may continue

#### Scenario: One test alone

- **WHEN** the operator switches the short test of a pool on, changes it or ends it
- **THEN** timers, files and failed runs of the long test stay as they are, and unit files go only with the last timer of their kind

#### Scenario: Failed test

- **WHEN** the unit ended without an error but the disk's log reports a failed test
- **THEN** the schedule shows failed

#### Scenario: Disk without self-tests

- **WHEN** a disk does not support them
- **THEN** the review leaves it out and names it

#### Scenario: Replaced disk

- **WHEN** a scheduled disk is replaced
- **THEN** the page marks the old one as missing and the new one as without a self-test

#### Scenario: Disk gone

- **WHEN** a test is due for a disk that is gone, and the operator then turns its self-tests off
- **THEN** the run shows as failed, and afterwards neither a timer nor a failed unit of that disk is left

#### Scenario: Helper killed in between

- **WHEN** the helper is killed between two steps of a change
- **THEN** the page shows what is left, and the same choice finishes or removes it

#### Scenario: One disk fails

- **WHEN** systemd does not switch on the timers of one of several disks
- **THEN** only that disk is taken back, and the result names it

#### Scenario: Name of a disk

- **WHEN** the stable name of a disk has a character that the helper does not accept
- **THEN** the review leaves the disk out and says why

#### Scenario: File of an earlier release

- **WHEN** a unit file holds the text of an earlier release of Zino
- **THEN** it does not count as changed by hand, and only a reviewed change replaces it

### Requirement: Honest results

The explorer SHALL show the last run, next run and state of each schedule and SHALL NOT show success without evidence.

#### Scenario: Snapshot failed silently

- **WHEN** sanoid could not take a due snapshot but its unit succeeded
- **THEN** the schedule shows as failed one hour after the snapshot was due

#### Scenario: Scrub not finished

- **WHEN** a scheduled scrub is paused or cancelled, or finds errors, and its unit ends well
- **THEN** the schedule shows paused, cancelled or the number of errors, and unknown once a later scan replaced it in the pool

#### Scenario: Host does not answer

- **WHEN** a reading of the schedules takes longer than two seconds
- **THEN** the page shows the last one and says so

#### Scenario: Pool not imported

- **WHEN** a scrub is due for a pool that is not imported
- **THEN** the schedule shows as failed with that reason, and is kept

#### Scenario: Result lost in a reboot

- **WHEN** systemd no longer knows the result and the journal cannot be read
- **THEN** the state is unknown, although systemd reports success for the unit

### Requirement: Schedules of others stay

The explorer SHALL show schedules it did not write as external, with their source and without controls, and SHALL never change their files.

#### Scenario: Foreign sanoid policy

- **WHEN** `/etc/sanoid/sanoid.conf` covers a dataset and the operator adds a policy in Zino
- **THEN** the review warns that each instance deletes the other's snapshots, the operator may continue, and the foreign file stays unchanged

#### Scenario: Another snapshot tool

- **WHEN** `zfs-auto-snapshot` covers a dataset and the operator adds a policy in Zino
- **THEN** the review names it and warns that both take snapshots, and the operator may continue

#### Scenario: smartd

- **WHEN** `smartd` runs with a test schedule and the operator adds self-tests
- **THEN** the review warns and shows the line from its configuration

#### Scenario: Own file changed by hand

- **WHEN** a unit or the configuration that Zino wrote was edited
- **THEN** the page shows it as changed by hand, and the helper refuses to replace it

### Requirement: Leftovers stay visible

A schedule whose dataset, pool or disk is gone SHALL stay listed with that reason and a way to remove it, and SHALL never be removed silently.

#### Scenario: Dataset destroyed over SSH

- **WHEN** a dataset with a policy is destroyed outside Zino
- **THEN** the policy shows **Dataset missing**, and the other policies keep running

#### Scenario: Another dataset under the name

- **WHEN** a dataset with a policy is renamed or its pool replaced, and another one has its name now
- **THEN** the policy shows that it belongs to another dataset

#### Scenario: Dataset destroyed in Zino

- **WHEN** an operator reviews the destruction of a dataset with a policy
- **THEN** the review names the policy that would be left
