# Evidence

"Guest" is the scenario `schedules` in a disposable Debian 13, Ubuntu 26.04 and Debian with the kernel and ZFS packages of Proxmox VE 9. An account without rights asks the queries of `serve`; the reports are the fixtures that `crates/core/tests/schedules.rs` reads. "Browser" is `tests/e2e/workspace/schedules.spec.js` on the invented NAS.

## 1. Read

| Part                                      | Proof                                                                                                                                                                                                                  |
| ----------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Timers, also of the operator              | Guest, with a drop-in, a timer of another name, one switched off and one that has never run                                                                                                                            |
| Pool not imported                         | Guest, with a scrub of a pool that is gone; Browser                                                                                                                                                                    |
| Result lost in a reboot                   | Unit tests only: `after_a_restart_only_the_journal_knows`. What systemd says after a restart was measured for the design                                                                                               |
| Late, skipped and stopped                 | Unit tests only: `a_success_needs_evidence`, `an_enabled_timer_that_does_not_run_is_shown`                                                                                                                             |
| Debian's cron job                         | Guest, with one pool excluded by its property                                                                                                                                                                          |
| Foreign sanoid configuration              | Guest, with a template and a dataset with a space in its name. The expected counts in `plain_files_resolve_like_sanoid_does` come from the function `init` of sanoid 2.2.0 and 2.3.0, run on the same text without ZFS |
| `zfs-auto-snapshot`                       | Guest. Only Ubuntu packages it; on the other two the scenario writes its two files                                                                                                                                     |
| `smartd`                                  | Unit and workspace tests only. The service does not run in virtual machines, so the guests prove that it is then not shown                                                                                             |
| No controls, also for a viewer            | Browser and `tests/e2e/workspace/roles.spec.js`                                                                                                                                                                        |
| A part that cannot be read claims nothing | `a_failed_reading_claims_nothing`                                                                                                                                                                                      |

Under the sandbox of the installed units: `e2e-service` finds the cron job and a timer with its next run on the page and no failed reading.

## 2. Scrub and TRIM

"Guest" is `e2e-schedules` on Debian 13, before the menu "Add schedule" was added. Ubuntu 26.04 and the Proxmox packages have not run yet. "Socket" is `crates/zino/tests/suite/helper/schedules.rs`. TRIM takes the same path with other names; only socket and browser tests cover it.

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
| Package purged, restart, next date                 | By hand on Debian 13 only, with the package of 0.4.0 around the new binary: a timer set through the web interface, purge, restart, and the clock moved over the first of the month |
