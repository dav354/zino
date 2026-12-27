# Evidence

Maps each scenario that works to its tests. **Guest** ran in disposable virtual machines, **browser** uses the invented NAS, every other name is a Rust test.

In the guest `serve` ran as a system account `zino` without a login shell, and root started its helper by hand. The units and the package have their own proof later.

## Helper

| Scenario                     | Test                                                                                                                                                                                  |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Two pools                    | Guest `e2e-sign-in` with two datasets of one pool, `helper_options_say_whom_it_serves_and_what_it_may_change`                                                                         |
| One of them is missing       | Guest `e2e-sign-in`, `the_grant_binds_the_native_name_pool_and_dataset`                                                                                                               |
| System dataset               | `a_change_of_the_running_system_is_reviewed_with_a_warning`, `the_warning_refuses_nothing`, both on fixtures: no guest runs from ZFS                                                  |
| Data beside the system       | `a_change_of_the_running_system_is_reviewed_with_a_warning`                                                                                                                           |
| Roles                        | Guest `e2e-sign-in`, `the_groups_decide_who_gets_which_role`                                                                                                                          |
| Refusals look alike          | Guest `e2e-sign-in` with a wrong password, an unknown name, the service account, no group, and a locked, an expired and a renewed account; `every_refusal_looks_the_same`             |
| Many attempts                | `one_attempt_at_a_time_holds_up_nothing_else`                                                                                                                                         |
| Secrets                      | Guest `e2e-sign-in` searches both logs and the journal, `every_refusal_looks_the_same`, `a_password_for_signing_in_leaves_no_copy`, `the_password_is_in_no_debug_output`              |
| Malformed attempt            | `an_oversized_or_strange_attempt_never_reaches_pam`, fuzz targets `request` and `reply`                                                                                               |
| Two administrators           | Guest `e2e-sign-in`, `the_history_and_the_log_name_who_did_it`, `work_on_files_names_who_started_it`, `a_forged_name_of_a_person_changes_only_its_own_field`, browser `roles.spec.js` |
| Started through sudo         | Every other guest scenario; `only_the_helper_of_a_service_verifies` for the refused sign-in                                                                                           |
| Wrong peer or no sudo        | Guest `e2e-sign-in` with `--user root` and an unknown account, `helper_requires_a_non_root_sudo_uid`                                                                                  |
| Host without sudo            | Guest `e2e-sign-in`                                                                                                                                                                   |
| Existing sudo rule           | Guest `e2e-sign-in`                                                                                                                                                                   |
| Restore without the grant    | Guest `e2e-service`, `a_service_restores_only_with_a_grant_of_its_own`                                                                                                                |
| Restore with the grant       | Guest `e2e-service` into a directory of root, `a_restore_that_root_granted_needs_no_right_of_the_peer`                                                                                |
| `--restore` for a person     | Guest `e2e-service`, `helper_options_say_whom_it_serves_and_what_it_may_change`                                                                                                       |
| Invalid dataset grant syntax | Guest `e2e-sign-in` for an invalid name, `helper_options_say_whom_it_serves_and_what_it_may_change`                                                                                   |

## Explorer

| Scenario                       | Test                                                                                                                                                           |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Restart of the service         | Guest `e2e-service`: three restarts under load, `a_client_accepted_just_before_the_stop_is_answered`                                                           |
| Address in the network         | Guest `e2e-service`, `a_listener_outside_loopback_is_refused`                                                                                                  |
| Through a reverse proxy        | Guest `e2e-service` with curl and a TLS proxy, not a browser; `an_external_address_is_accepted_only_when_named_and_with_a_secure_cookie`                       |
| Other name                     | Guest `e2e-service`, `forwarded_headers_change_nothing`                                                                                                        |
| Address without HTTPS          | `anything_but_one_https_address_is_refused`, `invalid_options_never_fall_back_to_another_command_or_port`                                                      |
| Unit named instead of `sudo`   | Guest `e2e-service`, `a_service_names_its_unit_and_the_file_of_its_options`                                                                                    |
| Helper missing                 | Guest `e2e-sign-in`, `a_read_only_helper_still_verifies_and_none_at_all_is_no_wrong_password`                                                                  |
| Groups change during a session | Guest `e2e-sign-in`                                                                                                                                            |
| Pages of a viewer              | Guest `e2e-sign-in`, `a_viewer_sees_every_page_and_no_way_to_change_something`, browser `roles.spec.js`                                                        |
| Forged request                 | Guest `e2e-sign-in`, `every_route_that_changes_something_refuses_a_viewer` with every form of the router, `a_viewer_cannot_apply_the_plan_of_an_administrator` |

## Saved history

| Scenario        | Test                                                                                                                            |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| Reboot          | Guest `e2e-service` with restarts and a downtime of 65 seconds instead of a reboot, `charts_show_what_an_earlier_process_saved` |
| Crash           | Guest `e2e-service` with SIGKILL, `a_failed_save_keeps_the_former_file`                                                         |
| Unreadable file | Guest `e2e-service`, `a_damaged_or_foreign_file_is_an_error_and_can_be_replaced`                                                |
| Disk full       | Guest `e2e-service`                                                                                                             |
