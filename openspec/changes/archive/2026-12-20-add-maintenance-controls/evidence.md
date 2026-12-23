# Maintenance controls evidence

## Checks

- `just fmt`, `just check`, `git diff --check` and `git diff --cached --check` on x86_64 Linux: 171 Rust tests, Clippy, fixtures, formatting and all 11 OpenSpec items passed. Nix omitted aarch64 Linux.
- `nix develop .#lab -c playwright test --config tests/e2e/playwright.config.js`: 21 Chromium demo tests passed, including refused maintenance posts and the panel without JavaScript.
- `nix develop .#lab -c bash tests/vm/capture.sh e2e`: all 20 Chromium tests and 27 harness steps passed on Debian 13 with OpenZFS 2.3.9. Pool history matched exactly five scrub and four TRIM commands between harness steps. No other storage drift, watched file changes, password in either log or outgoing IP traffic from the traced server. All three server restarts, the final shutdown and both helper stops exited 0. The guest built the write path before a CLI usage text correction and extraction of the UID parser; the final parser was checked locally.
- Running the debug binary as a regular user, `helper` without sudo exited 1. `tasks --port 8080`, `status --read-only`, `tasks follow extra` and `helper --port 8080` each exited 2.

## Scenario map

The [helper tests](../../../../crates/zino/tests/suite/helper.rs) and [router tests](../../../../crates/zino/tests/suite/maintenance.rs) use recorded Debian status, a fake privileged runner and real Unix sockets. Guest steps refer to [Playwright](../../../../tests/e2e/explorer.spec.js) and the [Debian harness](../../../../tests/vm/README.md#browser-scenarios). The [earlier helper probe](../../../../tests/vm/README.md#sudo-and-the-helper-socket) tested the sudo and socket assumptions separately from the executable.

### write-helper

| Scenario                         | Evidence                                                                                                                                                                                                                                                                          |
| -------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Started through sudo             | Guest `helper` and `helper-stop`: `alice` starts the helper through sudo, `serve` reaches it and SIGTERM removes the socket. `the_socket_serves_its_operator_and_disappears_on_stop` also checks the directory and socket modes, duplicate startup and sanitized terminal output. |
| Wrong peer or no sudo            | Guest `peer`: `bob` cannot connect, root receives `wrong_peer`, `alice` receives `hello`. `helper_requires_a_non_root_sudo_uid` in [main.rs](../../../../crates/zino/src/main.rs) covers missing, malformed and root UIDs at the parser, not by starting a root process.          |
| Helper missing                   | Guest `helper-stop` and `a_missing_or_read_only_helper_is_explained`: no Apply button, startup instructions, reads still available.                                                                                                                                               |
| Malformed or unknown request     | Fixture only: `malformed_and_unknown_requests_run_nothing` and `names_that_could_be_options_are_invalid` in [maintenance.rs](../../../../crates/core/src/maintenance.rs).                                                                                                         |
| Unknown pool or changed identity | Fixture only: `stale_wrong_and_disallowed_requests_are_refused_with_the_current_state` and `work_under_a_replaced_pool_hides_the_controls`.                                                                                                                                       |
| Read-only helper                 | Guest `helper-ro`: a plan made with a writable helper reaches its read-only replacement. `hello_reports_the_mode_and_runs_nothing` covers both modes.                                                                                                                             |

### maintenance-controls

| Scenario               | Evidence                                                                                                                                                                                                                                                                         |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Start a scrub          | Guest `helper`: plain forms show the command, then one running external scrub matches the root GUID and start time.                                                                                                                                                              |
| Pause, resume and stop | Guest `observe`: compare the task ID and state with the root scan and TRIM leaf after each command. Scrub uses no scripts; TRIM uses the live panel. `every_operation_uses_its_fixed_arguments` and `a_valid_pause_runs_one_fixed_command_and_reports_the_new_state` check argv. |
| Stale plan             | Guest `ssh-resume`: a real SSH resume invalidates a stop plan. Fixture only for expiry: `plans_expire_and_belong_to_their_session` advances the clock past two minutes and also tests a second session.                                                                          |
| Applied twice          | Fixture only: `preview_then_apply_runs_exactly_one_command` and `concurrent_submissions_take_the_plan_once` cover sequential and simultaneous replay.                                                                                                                            |
| Native failure         | Fixture only: `a_native_failure_shows_the_observed_state_without_success`, `a_disappearing_pool_blocks_apply` and `a_failed_root_reading_is_never_reported_as_done`.                                                                                                             |
| Read-only and demo     | Guest before `helper`, demo browser tests (`tests/e2e/demo.spec.js`, removed in 8cacb84) and `read_only_serve_has_no_controls_and_never_plans`.                                                                                                                                  |

### explorer-access

| Scenario                                     | Evidence                                                                                                                                                                                                                 |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Direct write request                         | Guest read-only posts, `write_attempts_are_refused_without_running_commands` in [web.rs](../../../../crates/zino/tests/suite/web.rs) and `invalid_or_disallowed_requests_get_no_plan`.                                   |
| Invalid native target                        | Fixture only: `invalid_or_disallowed_requests_get_no_plan` rejects an option and an absent pool; [task_names_are_escaped_in_the_panel](../../../../crates/zino/tests/suite/live.rs) checks a hostile name in write mode. |
| Cross-origin or anonymous write              | Router only: `anonymous_and_cross_origin_writes_are_refused_before_planning` and `preview_then_apply_runs_exactly_one_command` cover preview and apply.                                                                  |
| Explicit port                                | Demo Chromium on port 18082; guest `serve` on 18080.                                                                                                                                                                     |
| Invalid mode or options, Mixed command forms | Startup tests `invalid_options_never_fall_back_to_another_mode_or_port` and `local_commands_are_distinct_from_listeners`; exit checks above.                                                                             |

## Promises and limits

The [promises](../../../../VISION.md#promises-worth-testing) exercised here are opening existing pools without migration, observing SSH work across a server restart, reviewing commands and refusing concurrent changes. The helper is optional for reading. The network trace covers `serve` after listener startup, not the helper or installation. Uninstall, reboot and remote share access are not tested by this change.

The helper serializes its own commands, not SSH. An external change can still land between its last check and `zpool`. TRIM has a pool-scoped ID, not a native run identifier. The task panel does not infer a browser actor from a matching command.
