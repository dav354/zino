# Dataset change evidence

## Scope so far

This covers snapshot inventory and the helper's dataset grant. No dataset write exists yet. The [native probe](../../../tests/vm/README.md#dataset-writes-for-03) used OpenZFS directly and a literal sudo rule for `echo`. It does not establish that the helper enforces dataset permissions or that browser writes work.

## zfs-inventory

| Scenario                              | Evidence                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Snapshot created outside the explorer | Guest `change` in [Playwright](../../../tests/e2e/explorer.spec.js): after root creates `tank@root`, `tank/media@external` and `tank/volume@external` in read-only mode, Refresh shows only each dataset's own snapshot with the creation time from the root reading. [Router test](../../../crates/zfsui/tests/web.rs) `snapshots_refresh_independently_of_the_cached_inventory` switches from an empty guest reading to `tank/media@daily` without advancing the cache clock. [Host test](../../../crates/zfsui/tests/host.rs) `snapshot_queries_match_the_guest_and_stop_at_the_selected_dataset` compares the fixed query with Debian filesystem and volume captures. |
| Empty or failed snapshot reading      | The same router test checks a successful empty response, a replaced dataset and denied access. `inconsistent_snapshot_records_do_not_become_an_empty_list` checks names, type, GUID and creation time. `a_malformed_inventory_name_never_reaches_a_snapshot_query` and `a_vanished_selection_is_explained_and_never_replaced` check target selection. Denied, malformed, missing and replaced readings here are fixture tests.                                                                                                                                                                                                                                            |

[Demo Chromium](../../../tests/e2e/demo.spec.js) checks a synthetic snapshot and timestamp without a host reader.

## write-helper, partial

All fixture tests in [helper.rs](../../../crates/zfsui/tests/helper.rs) use the Debian inventory as the root reading. None of these is a guest test yet.

| Scenario                  | Evidence so far                                                                                                                                                                                 |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Existing sudo rule        | `scope_reports_the_grant_only_while_it_still_names_the_same_dataset`: `helper` and `helper --read-only` answer `scope` without a grant. Refusal of dataset writes follows with the first write. |
| Missing or invalid scope  | `the_grant_binds_the_native_name_pool_and_dataset`: invalid, missing and unreadable roots. `main` resolves the grant before binding the socket; the exit path itself is untested.               |
| Scope or target replaced  | `scope_reports_the_grant_only_while_it_still_names_the_same_dataset`: a new dataset GUID, a rename and a new pool GUID each answer `scope_changed`. Target GUIDs follow with the first write.   |
| Independent native checks | `dataset_requests_never_fall_back_to_another_version_or_shape`: unknown operations, extra fields and cross-version requests run nothing.                                                        |

The peer check precedes any parsing, so `other_peers_are_refused_before_reading_their_request` also covers version 2. `the_socket_answers_scope_and_logs_only_the_operation` checks the log label over a real socket pair.

## explorer-access, partial

| Scenario                     | Evidence so far                                                                                                                                                                                                                                                              |
| ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Invalid dataset grant syntax | `invalid_options_never_fall_back_to_another_mode_or_port` in [main.rs](../../../crates/zfsui/src/main.rs): a missing or option-like value, repetition, `--read-only`, extra arguments and `--datasets` outside `helper` all fail to parse, which exits 2 before any reading. |

## Checks

- After 2.2, `just fmt`, `just check` and `git diff --check`: 179 Rust tests, Clippy, fixtures, formatting and all 12 OpenSpec items passed. The operator documentation for `--datasets` follows with the first write.
- At 2.1, `just fmt`, `just check` and `git diff --check` on x86_64 Linux: 175 Rust tests, Clippy, fixtures, formatting and all 12 OpenSpec items passed. Nix omitted aarch64 Linux.
- `nix develop .#lab -c playwright test --config tests/e2e/playwright.config.js`: 21 Chromium demo tests passed.
- `nix develop .#lab -c bash tests/vm/capture.sh e2e`: all 20 Chromium tests and 27 harness steps passed on Debian 13 with OpenZFS 2.3.9. Native history again contained only the nine expected scrub and TRIM commands. No other storage drift, watched file changes, password in either log or outgoing IP traffic. The guest built before two stricter decoder checks: a snapshot name in a non-snapshot record and a creation time beyond RFC 3339. Both are fixture tests.
