# Task observation evidence

The [tasks lab](../../../../tests/vm/README.md#task-observation-for-02) supplied [Debian 13 / OpenZFS 2.3.9 recordings](../../../../tests/fixtures/debian-13/openzfs-2.3.9/tasks.json). Fixture tests feed these to Rust without running host tools. The guest harness, not Zino, changes storage and accounts.

## Checks

- `nix develop -c just check`: 121 Rust tests, fixture checks, Clippy, formatting and five strict OpenSpec validations on x86_64 Linux. No aarch64 run.
- `nix develop .#lab -c playwright test --config tests/e2e/playwright.config.js` after `cargo build --locked`: four local Chromium tests passed, including a context without JavaScript.
- `nix develop .#lab -c bash tests/vm/capture.sh e2e`: 16 Chromium tests passed against Debian 13, built with Debian Rust 1.96.0. All 13 [harness steps](../../../../tests/vm/README.md#the-explorer-end-to-end) passed. Two previous runs caught an unclassified journal refusal and a scrub that completed before the restart. The final run selects the system journal explicitly and tests the restart before pausing.
- `cargo audit` and `cargo deny check advisories bans sources` passed. Cargo-deny used its defaults. The lockfile adds a direct edge to the existing `futures-util` 0.3.34.

## Scenario map

**F** means fixture or in-process tests only unless another source is listed. [Parser](../../../../crates/core/tests/tasks.rs), [host](../../../../crates/zino/tests/host.rs) and [router and sampler](../../../../crates/zino/tests/live.rs) tests run with `cargo test --locked --workspace`. **L** means local demo (`tests/e2e/demo.spec.js`, removed in 8cacb84). **G** means [Chromium against the disposable guest](../../../../tests/e2e/explorer.spec.js).

### task-observation

| Scenario                      | Evidence                                                                                                                                                                                                                                                                  |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Scrub started over SSH        | F: `the_task_list_reports_a_scrub_started_over_ssh` uses recorded CLI output and an empty unit list. G: the `scrub` step starts a real guest-local SSH command with a restricted key.                                                                                     |
| Paused and resumed scrub      | F: `scrub_states_follow_native_status`, `a_unit_restart_resumes_the_same_scrub`. G: `pause` and `resume` preserve the ID; paused byte counts match root.                                                                                                                  |
| Scrub started by a timer unit | F: `origin_follows_the_unit_and_survives_its_end` combines native scan states with a synthetic unit list. G: the `unit` step identifies the real service. The harness started it directly, not by waiting for the calendar.                                               |
| TRIM across several devices   | F: `trim_is_one_task_per_pool`, `trim_uses_exact_leaf_totals_and_never_guesses_missing_bytes`.                                                                                                                                                                            |
| Resilver after a replacement  | F: `resilver_replaces_the_scrub_and_ignores_the_untrimmed_device`.                                                                                                                                                                                                        |
| Restart during a scrub        | F: `a_restarted_process_names_the_running_scrub_as_before` uses separate app instances. G: the native scan stayed `SCANNING` with its original start time and no pause across `restart`.                                                                                  |
| Work disappears               | F: `vanished_work_becomes_unknown_and_replaced_work_is_removed` checks disappearance and denied reads.                                                                                                                                                                    |
| Journal denied                | F: `journal_permission_errors_are_denials`, `history_is_denied_without_the_journal_group`. G: both system journal queries reported insufficient permissions as `alice`; the API returned `denied`.                                                                        |
| Journal readable              | F: `history_merges_zed_and_unit_lines_by_time`, `journal_tags_and_arbitrary_message_text_are_not_trusted`, `history_lists_zed_and_unit_lines_newest_first`. G: after `journal`, the page showed a ZED scrub event and the scrub service; the API included `scrub_resume`. |
| Denied native events          | F: the saved lab refusals are checked by `tests/fixtures/tasks.jq`. Neither privileged command is a Zino query. `the_task_status_query_matches_the_guest_capture` and the recording runner check the permitted reads.                                                     |

### live-updates

| Scenario                  | Evidence                                                                                                                                                                                                                                             |
| ------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Several clients           | F: `concurrent_pages_share_one_inventory_reading` counts one round for four concurrent pages. `shared_sampling_switches_from_idle_to_busy_and_back` compares two subscribers.                                                                        |
| No subscribers            | F: `sampling_runs_only_while_someone_listens` advances a paused clock before and after the subscription.                                                                                                                                             |
| Short disconnect          | F: `a_reconnect_replays_missed_events_or_falls_back_to_a_snapshot` checks replay by event ID.                                                                                                                                                        |
| Reconnect after restart   | F: `a_restarted_process_names_the_running_scrub_as_before` rejects the old cookie and checks a new epoch with the same task ID.                                                                                                                      |
| Slow subscriber           | F: `a_slow_subscriber_gets_a_fresh_snapshot` overflows the 64-event window while the second client consumes every change.                                                                                                                            |
| Two clients and a restart | G: `two clients rediscover the same SSH scrub after SIGTERM` closes one context and leaves one stream open. After restart the old cookie fails. Both clients sign in and see exactly one task with the old ID and advancing progress in a new epoch. |

### explorer-ui

| Scenario                   | Evidence                                                                                                                                    |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| Navigation keeps the panel | L: `the task panel follows the synthetic scrub on every page`. F: `every_page_shows_the_task_panel`, `task_names_are_escaped_in_the_panel`. |
| Without JavaScript         | L: `without scripts the panel shows the tasks as of page load`.                                                                             |
| Unknown values             | F: `every_page_shows_the_task_panel` checks unknown actor and rate. L: the demo shows an unknown actor.                                     |
| Demo task                  | L: one running synthetic scrub and a completed unit scrub, plus synthetic history.                                                          |

### explorer-access

| Scenario                     | Evidence                                                                                                                                                                                                                                                                                         |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Stream without a session     | F: `task_routes_require_a_session_and_run_no_query_without_one`. G: all three API routes returned 401 to anonymous requests.                                                                                                                                                                     |
| Session ends during a stream | F: `the_stream_ends_with_the_session`, `queued_replay_never_outlives_logout`, `an_open_stream_does_not_keep_a_session_alive`.                                                                                                                                                                    |
| Visible and hidden panels    | F: `visibility_extends_only_its_own_session_until_the_absolute_limit` advances two independent sessions through the idle and absolute deadlines. G: `only a visible panel sends keepalives` advances Chromium's clock and overrides page visibility. Tabs sharing one cookie share its deadline. |
| Demo stream                  | F: `the_demo_streams_synthetic_tasks_without_a_session`. L: the demo opens the stream without login, cookies or keepalives.                                                                                                                                                                      |

## Promises and limits

For the [vision promises](../../../../VISION.md#promises-worth-testing), the guest used existing imported pools. Both restarts and the final SIGTERM exited 0. No storage drift or changes under `/etc`, `/home/alice` or `/usr/local` appeared between harness steps. No generated password appeared in the server log. The SSH scrub continued independently of the foreground process and journal access. The trace recorded 543 lines and no IPv4 or IPv6 destinations in `connect`, `sendto` or `sendmsg` after listener startup. It does not cover startup before attachment. The full installer, removal, reboot and share tests remain future work. A unit match is evidence of an active service, not proof of a human initiator. Scans started within the same second can share an ID; TRIM has no stable start time. A single failed inventory query and a real tool/module version mismatch remain fixture-only from 0.1.
