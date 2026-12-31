# Evidence

"Guest" is the scenario `schedules` in a disposable Debian 13, Ubuntu 26.04 and Debian with the kernel and ZFS packages of Proxmox VE 9. An account without rights asks the queries of `serve`; the reports are the fixtures that `crates/core/tests/schedules.rs` reads. "Browser" is `tests/e2e/workspace/schedules.spec.js` on the invented NAS.

## 1. Read

| Part                                            | Proof                                                                                                                                                                                                                  |
| ----------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Timers, also of the operator                    | Guest, with a drop-in, a timer of another name, one switched off and one that has never run                                                                                                                            |
| Pool not imported                               | Guest, with a scrub of a pool that is gone; Browser                                                                                                                                                                    |
| Result lost in a reboot                         | Unit tests only: `after_a_restart_only_the_journal_knows`. What systemd says after a restart was measured for the design                                                                                               |
| Weekly and monthly timer of one pool            | Unit test only: `two_timers_do_not_share_one_result`                                                                                                                                                                   |
| Cron while the pools cannot be read, `@monthly` | Unit tests only: `a_cron_job_for_unknown_pools_is_a_gap` and the one for lines of cron                                                                                                                                 |
| Late, skipped and stopped                       | Unit tests only: `a_success_needs_evidence`, `an_enabled_timer_that_does_not_run_is_shown`                                                                                                                             |
| Debian's cron job                               | Guest, with one pool excluded by its property                                                                                                                                                                          |
| Foreign sanoid configuration                    | Guest, with a template and a dataset with a space in its name. The expected counts in `plain_files_resolve_like_sanoid_does` come from the function `init` of sanoid 2.2.0 and 2.3.0, run on the same text without ZFS |
| `zfs-auto-snapshot`                             | Guest. Only Ubuntu packages it; on the other two the scenario writes its two files. Labels: unit test only                                                                                                             |
| `smartd`                                        | Unit and workspace tests only. The service does not run in virtual machines, so the guests prove that it is then not shown                                                                                             |
| No controls, also for a viewer                  | Browser and `tests/e2e/workspace/roles.spec.js`                                                                                                                                                                        |
| A part that cannot be read claims nothing       | `a_failed_reading_claims_nothing`                                                                                                                                                                                      |

Under the sandbox of the installed units: `e2e-service` finds the cron job and a timer with its next run on the page and no failed reading.

## 2. Scrub and TRIM

"Guest" is `e2e-schedules`, for scrubs and for TRIM, on Debian 13, Ubuntu 26.04 and Debian with the packages of Proxmox VE 9. "Socket" is `crates/zino/tests/suite/helper/schedules.rs`, which runs the changes of timers for scrub and TRIM alike.

| Scenario                                           | Proof                                                                                                                                                                              |
| -------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Monthly scrub, taken over from cron and given back | Guest, socket, Browser                                                                                                                                                             |
| Second step fails, helper killed in between        | Guest: SIGKILL while the property is set, then the same choice again; socket: a failure at each step                                                                               |
| First run is overdue                               | Guest: a stamp 40 days old, compared with the next run that systemd names                                                                                                          |
| Pool name with a space or another character        | Unit and workspace tests, socket                                                                                                                                                   |
| Changed template, masked timer                     | Guest, also a change after the review; socket                                                                                                                                      |
| Stopped cron                                       | Guest, socket                                                                                                                                                                      |
| Running scrub                                      | Guest                                                                                                                                                                              |
| Timer turned off later                             | Guest, Browser                                                                                                                                                                     |
| Without the grant, no free arguments               | Socket, `roles.spec.js` for a viewer                                                                                                                                               |
| Grant withdrawn                                    | Guest: the timer stays on, the form names the option                                                                                                                               |
| One menu for every kind, changes from the row      | Workspace test `one_menu_offers_what_a_pool_can_have`; Browser, by keyboard, without scripts and at 390 px; `roles.spec.js` for a viewer                                           |
| Free time: set, changed, packaged again, off       | Guest, with the text of the file and the next run that systemd names; socket; Browser, with and without scripts                                                                    |
| Not a time, unusual time                           | Guest for a line of cron, an unknown word and a date that never comes; workspace tests; Browser                                                                                    |
| The time is the only text                          | Socket: `a_hostile_time_never_reaches_a_unit`; the fuzz target `request`                                                                                                           |
| Killed between file and reload                     | Guest: SIGKILL while `daemon-reload` waits, then the same request; socket: the state after each step, then the same time, another one and Off                                      |
| Drop-in changed by hand                            | Guest, socket, workspace test                                                                                                                                                      |
| Runs at its date without Zino                      | Guest: service and helper stopped, the clock moved by two hours. A second drop-in takes away the random delay for this step only                                                   |
| Slow host, client that hangs up                    | Socket only: `a_slow_host_gets_no_further_step`, `nothing_starts_for_a_client_that_hung_up`                                                                                        |
| Scrub not finished                                 | Guest: paused and cancelled, while the unit reports success. Errors found and a later scan: unit test `the_pool_says_how_a_scrub_ended` only                                       |
| Host does not answer                               | Workspace test only: `a_host_that_hangs_is_asked_once_and_delays_no_page`                                                                                                          |
| Nothing scrubs the pool, unclear state             | Guest, workspace tests                                                                                                                                                             |
| Package purged, restart, next date                 | By hand on Debian 13 only, with the package of 0.4.0 around the new binary: a timer set through the web interface, purge, restart, and the clock moved over the first of the month |

## 3. Self-tests

"Guest" is `e2e-self-tests` on Debian 13, Ubuntu 26.04 and Debian with the kernel and ZFS packages of Proxmox VE 9, with an emulated SATA disk that keeps a log of its tests. "Socket" is `crates/zino/tests/suite/helper/selftests.rs`, "workspace" the file of that name in `suite/workspace`. The real unit files, `systemctl` and the sandbox of `zino-helper.service` run only in the guest.

| Scenario                                       | Proof                                                                                                                                                                                                                |
| ---------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Each test on and off by itself                 | Guest, socket, workspace, Browser. A host with both on, as one plan once left it, reads as two schedules: unit test and socket                                                                                       |
| Hardened units                                 | Guest: `systemd-analyze verify` is silent, `security` gives 1.7, and a test started by the unit is in the log of the disk. That a unit reaches no other disk was measured once with these files, not in the scenario |
| Failed test                                    | Unit and workspace tests only: no emulated disk fails a test                                                                                                                                                         |
| Disk without self-tests                        | Guest: the NVMe drive of QEMU, with smartctl 7.4 and 7.5; workspace                                                                                                                                                  |
| Replaced disk, disk gone                       | Guest: the disk is pulled, its run fails, and "off" leaves no failed unit; workspace for the disk that takes its place                                                                                               |
| Helper killed in between                       | Guest: SIGKILL at `daemon-reload`, `enable` and `reset-failed`, also after a drop-in was written, then the same or another choice; socket: after every step of 13 changes, while the other test stays on             |
| Time of a test: set, changed, usual again, off | Guest, with the text of the file and the date that systemd names; socket; Browser, with and without scripts                                                                                                          |
| Two pools with different times                 | Guest: a change and the end of one leave the files and dates of the other; socket                                                                                                                                    |
| Not a time                                     | Guest for a line of cron, an unknown word and a date that never comes; workspace and socket: `a_time_that_systemd_refuses_starts_nothing`                                                                            |
| Tests that can meet                            | Guest and Browser for the warning; unit and workspace tests                                                                                                                                                          |
| One disk fails                                 | Guest: one of 24 timers does not start, the others stay on. If one is masked, systemd enables none, and nothing changes; socket                                                                                      |
| Name of a disk                                 | Guest: 24 names with `-`, `_`, `:`, `.`, `+`, `=` and `@`, also one that begins with a dot, compared with `systemd-escape`; unit tests for refused names                                                             |
| Many disks                                     | Guest: 24 disks with a drop-in each, one test after the other on, to another time and off; each step took 2 to 3 seconds from Apply to the result, and the test fails above the 20 that the helper has               |
| Own file or drop-in changed by hand            | Guest, socket                                                                                                                                                                                                        |
| Drop-in of someone else                        | Socket: `a_drop_in_of_someone_else_is_never_touched`; workspace                                                                                                                                                      |
| File of an earlier release                     | Unit test `a_text_of_a_former_release_is_known` with an invented text: no earlier release wrote one                                                                                                                  |
| `smartd`                                       | Unit and workspace tests only, as in section 1                                                                                                                                                                       |
| Next date without Zino                         | Guest: Zino stopped, the clock moved to the date of the drop-in, and the long test is in the log of the disk                                                                                                         |
| Package purged, restart, next date             | By hand on Debian 13 only, with a package around the new binary: times set through the web interface, purge, restart, and the clock moved over both dates. A second drop-in takes away the random delay              |
| Without the grant, viewer, forged fields       | Socket, workspace, `roles.spec.js`                                                                                                                                                                                   |

**Open:** no NVMe or SAS disk with self-tests was available, so whether a test of theirs starts under the hardening is unproven.

## 4. Snapshots

"Socket" is `crates/zino/tests/suite/helper/policies.rs`, "workspace" is `suite/workspace/snapshots.rs`, and "unit" the tests beside `crates/core/src/schedule/{policy,snapshots}.rs`. "Guest" is `e2e-snapshots` with the packaged sanoid. It also kills the helper before `daemon-reload`, before the timer is on and before it goes off. A refused file is one that sanoid cannot read without its own defaults. As the account of `serve`, `sanoid --readonly` works with directories of its own.

| Scenario                         | Proof                                                                                                                          |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| New policy, retention as text    | Unit, socket, workspace, Browser with and without scripts                                                                      |
| Text that is not clear           | Unit, workspace, Browser                                                                                                       |
| Older snapshots expire           | Unit test of the rule that the review uses. Guest: sanoid deletes exactly those                                                |
| Refused configuration            | Socket, workspace: `a_failed_step_brings_the_former_state_back`; guest                                                         |
| Name that sanoid gets wrong      | Unit, socket                                                                                                                   |
| sanoid missing                   | Unit, workspace                                                                                                                |
| Manual snapshot                  | Unit and workspace for the review; guest                                                                                       |
| Earlier sanoid snapshots         | Workspace: `what_the_next_run_deletes_is_named_and_confirmed`                                                                  |
| A kind set to zero, held, cloned | Unit; workspace for a hold; guest for a hold and a clone                                                                       |
| A count is lowered               | Workspace, Browser                                                                                                             |
| Policy removed                   | Socket, workspace, Browser                                                                                                     |
| Snapshot failed silently         | Unit: `only_a_young_snapshot_of_each_kind_proves_a_policy`; workspace; guest                                                   |
| Dataset missing or replaced      | Workspace: `a_dataset_that_goes_leaves_a_policy_that_can_end`, also the note when a dataset is destroyed; guest after a rename |
| Foreign sanoid policy            | Workspace, Browser                                                                                                             |
| Time in the names                | Guest in Asia/Kolkata                                                                                                          |
