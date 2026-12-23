# CLI preview evidence

## Checks

- `just fmt`, `just check`, `git diff --check` and `git diff --cached --check` on x86_64 Linux: 217 Rust tests, Clippy, fixtures, formatting and all 15 OpenSpec items passed. Nix omitted aarch64 Linux.
- `nix develop .#lab -c bash tests/vm/capture.sh e2e`: all 21 Chromium tests and 36 harness steps passed on Debian 13 with OpenZFS 2.3.9. In the `datasets` step `alice` and root ran `zino plan` with the helper running; storage and the watched paths stayed unchanged, and pool history contained only the reviewed browser commands as before.
- Running the debug binary on a host without ZFS, `plan scrub pause tank` exited 1 with an unavailable reading, `plan --port 8080` and `plan set tank dedup=on` exited 2.

## Scenario map

Router and CLI tests share the same fake readings: [datasets.rs](../../../../crates/zino/tests/suite/datasets.rs) and [maintenance.rs](../../../../crates/zino/tests/suite/maintenance.rs). Guest steps refer to [Playwright](../../../../tests/e2e/explorer.spec.js) and the [Debian harness](../../../../tests/vm/README.md#browser-scenarios).

### cli-previews

| Scenario                      | Evidence                                                                                                                                                                                                                                                                                                                                                                                                        |
| ----------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Same preview as the browser   | Guest `datasets`: `plan inherit tank/media compression` printed every effect line the browser showed for the same change, and `plan scrub start tank` the same command. `the_terminal_shows_the_same_dataset_previews_as_the_browser` compares a set, a limit cleared with `none` and a recursive snapshot line by line; `the_terminal_shows_the_same_maintenance_preview_and_refusal` does the same for scrub. |
| Refused change                | Guest `datasets`: a recursive `taken` snapshot exited 3 with the browser's reason. `the_terminal_refuses_with_the_browser_reasons_and_exit_codes` covers a taken name, an option-like name, an unsupported value, quota inheritance, a missing dataset and a no-op; the maintenance test prints the observed state on stdout.                                                                                   |
| Failed reading or invalid use | `the_terminal_refuses_with_the_browser_reasons_and_exit_codes` for a denied reading (exit 1); `invalid_options_never_fall_back_to_another_mode_or_port` in [main.rs](../../../../crates/zino/src/main.rs) for usage (exit 2).                                                                                                                                                                                   |
| No side effects               | Guest `datasets`: root was refused with exit 1 and no output; storage and watched paths stayed unchanged while the helper ran. `zino plan` has no socket parameter, so it cannot reach the helper.                                                                                                                                                                                                              |

### explorer-access

| Scenario                                                             | Evidence                                                                                                                                     |
| -------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| Mixed command forms                                                  | `plan --port 8080` and other malformed `plan` forms in `invalid_options_never_fall_back_to_another_mode_or_port`; the debug binary exited 2. |
| Explicit port, Invalid mode or options, Invalid dataset grant syntax | Unchanged; see the [dataset change evidence](../2026-12-20-add-dataset-changes/evidence.md).                                                 |

## Limits

`plan` cannot know which helper runs or whether Apply would be granted; it names the grant Apply needs. The browser additionally refuses plans over the helper's request limit, which the terminal does not check. Both previews read the same state at different moments; a change in between makes them differ, as the browser's Apply would also notice.
