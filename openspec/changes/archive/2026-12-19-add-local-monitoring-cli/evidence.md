# Local monitoring CLI evidence

## Checks

- `nix develop -c just fmt`, `nix develop -c just check` and `git diff --check` on x86_64 Linux: 132 Rust tests, fixture checks, Clippy, formatting and strict OpenSpec validation passed. Nix omitted aarch64 Linux.
- On the developer laptop without OpenZFS, `status` and `tasks` exited 1 with `unavailable`; `tasks follow` printed no empty task list and exited 0 after SIGINT; invalid forms exited 2.
- `nix develop .#lab -c bash tests/vm/capture.sh e2e`: all 16 Chromium tests and all 12 harness steps passed in the Debian 13 guest. Both restarts and the final SIGTERM exited 0, with no storage drift, no changed watched files and no outgoing connections from `serve`. The first run failed: it compared `allocated` and `free` with a root reading taken seconds later, while the running scrub kept recording progress. The harness now reads as root right after `status`; GUID, health and size must match exactly and `allocated` and `free` within 1 MiB.

## Scenario map

**F** means [CLI tests](../../../../crates/zfsui/tests/cli.rs) with recorded guest output and a paused clock. **U** means the [startup unit tests](../../../../crates/zfsui/src/main.rs). **G** means the [Debian guest harness](../../../../tests/vm/README.md#the-explorer-end-to-end) with checks in [Playwright](../../../../tests/e2e/explorer.spec.js).

### monitoring-cli

| Scenario                            | Evidence                                                                                                                                                                                                                                                    |
| ----------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Status over SSH                     | F: `status_reports_versions_and_a_degraded_pool_exactly` checks the captured versions, the degraded `archive` and exact byte counts, and only two queries. G: in `restart`, with `serve` stopped, `alice`'s output matches the root reading for every pool. |
| No pools versus unreadable pools    | F: `an_empty_host_differs_from_an_unreadable_one` and `malformed_readings_fail_instead_of_looking_empty`. Only fixtures; the guest never denies the pool listing during CLI runs.                                                                           |
| Invalid privilege or unsafe text    | G: root gets exit 1, no stdout and the refusal message. F: `terminal_controls_in_host_names_are_shown_not_executed` uses an escape, BEL and bidi override in a pool name.                                                                                   |
| Tasks without journal access        | F: `tasks_without_the_journal_still_show_the_scrub`. G: in `restart`, `alice` lacks `systemd-journal`; `tasks` shows the external scrub and reports the journal on stderr.                                                                                  |
| Readable maintenance history        | F: `readable_history_is_context_not_more_tasks` with the readable guest journal. Not exercised in the guest; the CLI runs before `journal`.                                                                                                                 |
| Follow through failure and recovery | F: `follow_reports_pause_failure_and_recovery_of_one_scrub` and `vanished_work_is_unknown_never_completed`. The denied reading is simulated.                                                                                                                |
| Interrupt the observer              | F: `interrupting_follow_stops_sampling` checks that no query runs after stop. G: in `pause`, `timeout -s INT` ends `follow` with exit 0, the next root reading still shows the same paused scan and storage and watched paths stayed unchanged.             |

### explorer-access

| Scenario                               | Evidence                                                                                                                                                                                                                    |
| -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Explicit port, Invalid mode or options | U: `mode_and_port_are_selected_only_at_startup`, `invalid_options_never_fall_back_to_another_mode_or_port`.                                                                                                                 |
| Mixed command forms                    | U: the same invalid list covers `status --read-only`, `status --port`, `tasks --port`, `tasks follow extra`; `local_commands_are_distinct_from_listeners` covers the valid forms. Exit 2 was checked by hand on the laptop. |

## Limits

Each follower samples independently, and journal snapshots can miss lines. The CLI output is for people; no stable machine format is promised. Other OpenZFS releases, a real tool/module mismatch and non-C locales were not tested.
