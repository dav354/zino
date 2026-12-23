# Rebuilt interface evidence

## Checks

- On x86_64 Linux: `nix flake check`, strict OpenSpec validation, Clippy, all Rust tests and the fixture checks passed. Nix omitted aarch64 Linux.
- `tests/e2e/workspace/` in Chromium against the invented NAS: 43 tests passed, among them axe-core with the WCAG 2.2 A and AA rules on twelve pages, the menu and a dialog, in light, dark and at 400 pixels, and image comparisons of four views in light and dark.
- `tests/vm/capture.py e2e`: all seven browser scenarios (`explorer`, `datasets`, `lifecycle`, `keys`, `maintenance`, `files`, `interruption`) passed in Debian 13 guests. The last run on 2026-12-24 repeated `explorer` alone after one of its expectations was corrected.

## Scenario map

**R** means Rust tests, **B** the browser tests against the [invented NAS](../../../../crates/zino/tests/common/nas.rs), which are fixture-only, and **G** browser tests against a Debian guest with real pools.

### explorer-ui

| Scenario                                 | Evidence                                                                                                                                                                                             |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Move between resources                   | B `tabs and tree change the URL while tree and tasks keep their state`                                                                                                                               |
| Unavailable action                       | R `unavailable_actions_stay_visible_with_their_reason`; B `the menu and a snapshot lead to reviewed actions`                                                                                         |
| Edit a property from its row             | B `properties change together in one dialog with a live command`; R `the_property_form_starts_from_the_current_value_and_keeps_entries`                                                              |
| Act on a snapshot                        | B `the menu and a snapshot lead to reviewed actions`; R `a_snapshot_has_its_own_page_with_what_it_allows`; G `lifecycle`                                                                             |
| Create a dataset in a dialog             | B `a dataset is created in one dialog that returns to its button`; R `a_reviewed_creation_reaches_the_nas_once`                                                                                      |
| Session expires in a dialog              | B `a dialog explains an ended session and a lost connection`; R `an_ended_session_never_puts_the_sign_in_page_into_a_fragment`                                                                       |
| Workflow without scripts                 | B `without scripts the same creation completes on full pages`; G `datasets`, `lifecycle`, `keys`, `maintenance` and `interruption` run with JavaScript off                                           |
| Close a dialog early                     | B `closing the dialog cancels a review but not Apply`                                                                                                                                                |
| Quota with a unit                        | B `properties change together in one dialog with a live command`; R `sizes_are_exact_in_both_directions`                                                                                             |
| Invalid size                             | R `the_property_form_starts_from_the_current_value_and_keeps_entries`, `sizes_are_exact_in_both_directions`                                                                                          |
| Sort by size                             | B `tables sort by value and return to the original order`                                                                                                                                            |
| Fold a subtree                           | B `the context menu folds the tree by pointer and keyboard`                                                                                                                                          |
| System and explicit appearance           | B `system appearance follows the OS until a fixed choice is made`                                                                                                                                    |
| Health and focus remain readable         | B `keyboard focus and health labels stay readable at 200 percent zoom`, `the tree resizes by keyboard and never widens a narrow page`, `axe finds no barriers in light at 400 pixels`                |
| Defaults and isolation                   | B `without scripts the system appearance applies and no choice is offered`; R `the_csp_allows_only_own_scripts_and_connections`                                                                      |
| Refresh failure                          | R `a_failed_refresh_keeps_the_last_reading_marked_stale`; G `denied access keeps the last reading, marked stale`                                                                                     |
| Host with no pools                       | R `an_empty_host_is_not_an_error`; G `a host without pools shows a valid empty state`                                                                                                                |
| Host without OpenZFS                     | R `a_failed_reading_is_an_error_not_an_empty_inventory`                                                                                                                                              |
| Navigation keeps the panel               | B `resize and collapse stay local to the tab across navigation`                                                                                                                                      |
| Without JavaScript                       | B `without scripts the panel shows the tasks as of page load`                                                                                                                                        |
| Unknown values                           | B `the task panel follows a running scrub on every page`; G `two clients rediscover the same SSH scrub after SIGTERM`                                                                                |
| Check history while inspecting a dataset | B `inline history is on demand and shares the existing task stream`; G `the journal group unlocks history and an active unit is identified`                                                          |
| No automatic journal reads               | B `inline history is on demand and shares the existing task stream`                                                                                                                                  |
| Updates while tasks are out of view      | B `a task update received while collapsed replaces the previous row`                                                                                                                                 |
| Session expires before opening History   | B `history distinguishes empty, denied, failed and signed-out responses`                                                                                                                             |
| Late history response                    | B `late history cannot replace a newer snapshot or inject markup`                                                                                                                                    |
| History is empty or unavailable          | B `history distinguishes empty, denied, failed and signed-out responses`                                                                                                                             |
| History without scripts                  | B `without scripts the panel shows the tasks as of page load`                                                                                                                                        |
| Log, cache and spare                     | R `devices_beside_the_data_keep_their_class` on a capture from OpenZFS 2.4.4, `the_pool_page_lists_every_device_with_its_role_and_kind`, `only_open_devices_are_looked_up_and_a_spare_is_no_problem` |
| Unknown disk                             | R `missing_facts_stay_unknown_and_virtual_disks_claim_no_medium`, `only_open_devices_are_looked_up_and_a_spare_is_no_problem`                                                                        |
| Load of a disk                           | R `a_gap_splits_the_curve`; B `maintenance opens in the dialog and refreshes the pool page`                                                                                                          |

### explorer-access

| Scenario                        | Evidence                                                                                                                                                                      |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Direct write request            | R `write_attempts_are_refused_without_running_commands`, `invalid_or_disallowed_requests_get_no_plan`; G `write attempts and cross-origin posts are refused`                  |
| Invalid native target           | R `a_malformed_inventory_name_never_reaches_a_snapshot_query`, `property_plans_are_refused_before_any_command`                                                                |
| Cross-origin or anonymous write | R `anonymous_and_cross_origin_writes_are_refused_before_planning`, `a_dialog_request_passes_the_same_checks_as_a_page`; G `write attempts and cross-origin posts are refused` |
| Read-only dataset pages         | R `unavailable_actions_stay_visible_with_their_reason`; G `explorer` serves read-only                                                                                         |
| Stream without a session        | R `task_routes_require_a_session_and_run_no_query_without_one`                                                                                                                |
| Session ends during a stream    | R `the_stream_ends_with_the_session`, `queued_replay_never_outlives_logout`                                                                                                   |
| Visible and hidden panels       | R `visibility_extends_only_its_own_session_until_the_absolute_limit`; G `only a visible panel sends keepalives`                                                               |
| Explicit port                   | R `the_port_is_selected_only_at_startup`; G every scenario reaches the forwarded loopback port                                                                                |
| Invalid mode or options         | R `invalid_options_never_fall_back_to_another_command_or_port`                                                                                                                |
| Mixed command forms             | R `invalid_options_never_fall_back_to_another_command_or_port`, `local_commands_are_distinct_from_listeners`                                                                  |
| Invalid dataset grant syntax    | R `invalid_options_never_fall_back_to_another_command_or_port`                                                                                                                |

### maintenance-controls

| Scenario            | Evidence                                            |
| ------------------- | --------------------------------------------------- |
| Read-only pool page | R `read_only_serve_has_no_controls_and_never_plans` |

### live-metrics

| Scenario                            | Evidence                                                                                                                                                           |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Open the dashboard later            | R `metrics_need_a_session_but_are_measured_without_one`                                                                                                            |
| Range cannot be loaded              | B `a range that cannot be loaded leaves the old one named`                                                                                                         |
| Interrupted measurement             | R `missing_readings_stay_a_gap_and_old_rounds_disappear`; B `a gap in the history is neither zero nor a line`                                                      |
| Load of single devices              | R `device_series_are_reported_only_on_request`; B `the dashboard shows the host load from one stream`; G `two clients rediscover the same SSH scrub after SIGTERM` |
| Short peak                          | R `a_short_peak_survives_in_a_long_range`, `range_mean_weights_samples_not_intervals`; B `new metric intervals refresh history without a polling timer`            |
| Restart                             | R `metrics_need_a_session_but_are_measured_without_one`; B `the dashboard shows the host load from one stream`                                                     |
| Memory with a large ARC             | B `the dashboard shows the host load from one stream`                                                                                                              |
| Two dashboards and a task-only page | R `dashboards_share_one_collector_that_outlives_them`                                                                                                              |
| Many tabs                           | B `hidden tabs leave connections for the visible one`                                                                                                              |
| Lag and reconnect                   | R `a_stalled_dashboard_gets_the_latest_sample_without_a_backlog`                                                                                                   |
| Missing or expired session          | R `metrics_need_a_session_but_are_measured_without_one`, `the_metrics_stream_ends_with_the_session_and_does_not_extend_it`                                         |
| Known counter deltas                | R `guest_workloads_give_the_expected_rates`                                                                                                                        |
| Independent device rates            | R `only_whole_devices_with_io_are_listed_and_virtual_ones_are_marked`                                                                                              |
| Missing baseline or reset           | R `resets_replacements_and_missing_time_are_unknown_but_zero_is_zero`                                                                                              |
| Partial source failure              | R `one_failed_source_leaves_the_others`                                                                                                                            |
| Stacked devices                     | R `stacked_devices_do_not_count_twice`, including a failed interface lookup                                                                                        |

### task-observation

| Scenario                        | Evidence                                                                                                                                                                                       |
| ------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Snapshot created in the browser | B `the menu and a snapshot lead to reviewed actions` watches a second page                                                                                                                     |
| Unknown outcome                 | R `a_change_nobody_confirmed_is_unknown_and_not_failed`, `an_unknown_step_is_not_called_failed`, `a_failed_root_reading_is_never_reported_as_done`                                             |
| Connection lost during Apply    | R `an_apply_finishes_without_its_browser`                                                                                                                                                      |
| Restart                         | R `a_restarted_process_names_the_running_scrub_as_before`; G `two clients rediscover the same SSH scrub after SIGTERM`. The results live only in memory, so no test checks that they are gone. |

### dataset-changes

| Scenario                          | Evidence                                                                                                                               |
| --------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| Override an inherited value       | R `overriding_an_inherited_value_runs_one_set_and_verifies_the_local_source`; G `datasets`                                             |
| Return to inheritance             | R `returning_to_inheritance_expects_the_nearest_local_ancestor_or_the_default`; G `datasets`                                           |
| Override shields a branch         | R `a_property_preview_shows_inheritance_and_runs_one_set`, `reset_previews_each_override_and_refuses_a_changed_branch`                 |
| Change access time or record size | R `access_time_and_record_size_are_verified_like_any_local_value`, `a_record_size_above_the_hosts_limit_is_refused`                    |
| Set or clear space limits         | R `inherit_and_limit_previews_say_what_they_return_to`; G `datasets`                                                                   |
| Clear a local limit               | R `clearing_a_limit_expects_a_local_zero_not_the_default`                                                                              |
| Inheritance changed after preview | R `reset_previews_each_override_and_refuses_a_changed_branch`, `property_plans_are_refused_before_any_command`                         |
| Unsupported property or value     | R `unsupported_property_requests_get_no_plan`, `unsupported_targets_values_and_inheritance_are_never_planned`                          |
| Several changes in one review     | R `several_properties_take_one_review_and_stop_at_the_first_failure`; B `properties change together in one dialog with a live command` |
| Failure among several changes     | R `several_properties_take_one_review_and_stop_at_the_first_failure`                                                                   |
| Refused value keeps the form      | R `the_property_form_starts_from_the_current_value_and_keeps_entries`                                                                  |

## Limits

Only Chromium was tested. axe-core finds a part of the possible barriers; screen readers, forced colors and real browser zoom were not tested. Disk symbols and device classes rest on fixtures, because the guests have only virtual disks. The dashboard's appearance is not compared as an image, because its values move.
