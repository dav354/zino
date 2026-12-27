# Evidence

Maps each scenario that works to its tests. **Guest** ran in disposable virtual machines, **browser** uses the invented NAS, every other name is a Rust test.

In the guest both services ran through the units of the package, whose path, port, options and logs a drop-in changed. The unchanged package has its own [proof](#installation).

## Helper

| Scenario                     | Test                                                                                                                                                                                  |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Two pools                    | Guest `e2e-sign-in` with two datasets of one pool, `helper_options_say_whom_it_serves_and_what_it_may_change`                                                                         |
| One of them is missing       | Guest `e2e-sign-in`, `a_missing_grant_keeps_nobody_out`, `a_missing_dataset_is_taken_up_once_and_never_replaced`                                                                      |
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

| Scenario                       | Test                                                                                                                                                                   |
| ------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Restart of the service         | Guest `e2e-service`: three restarts under load, `a_client_accepted_just_before_the_stop_is_answered`                                                                   |
| Address in the network         | Guest `e2e-service`, `a_listener_outside_loopback_is_refused`                                                                                                          |
| Through a reverse proxy        | [Proof](#installation) in a browser through nginx and Caddy, guest `e2e-service` with curl; `an_external_address_is_accepted_only_when_named_and_with_a_secure_cookie` |
| Other name                     | Guest `e2e-service`, `forwarded_headers_change_nothing`                                                                                                                |
| Address without HTTPS          | `anything_but_one_https_address_is_refused`, `invalid_options_never_fall_back_to_another_command_or_port`                                                              |
| Unit named instead of `sudo`   | Guest `e2e-service`, `a_service_names_its_unit_and_the_file_of_its_options`                                                                                            |
| Helper missing                 | Guest `e2e-sign-in`, `a_read_only_helper_still_verifies_and_none_at_all_is_no_wrong_password`                                                                          |
| Groups change during a session | Guest `e2e-sign-in`                                                                                                                                                    |
| Pages of a viewer              | Guest `e2e-sign-in`, `a_viewer_sees_every_page_and_no_way_to_change_something`, browser `roles.spec.js`                                                                |
| Forged request                 | Guest `e2e-sign-in`, `every_route_that_changes_something_refuses_a_viewer` with every form of the router, `a_viewer_cannot_apply_the_plan_of_an_administrator`         |

## Saved history

| Scenario        | Test                                                                                                                                |
| --------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| Reboot          | [Proof](#installation) with 80 seconds switched off, guest `e2e-service` with restarts, `charts_show_what_an_earlier_process_saved` |
| Crash           | Guest `e2e-service` with SIGKILL, `a_failed_save_keeps_the_former_file`                                                             |
| Unreadable file | Guest `e2e-service`, `a_damaged_or_foreign_file_is_an_error_and_can_be_replaced`                                                    |
| Disk full       | Guest `e2e-service`                                                                                                                 |

## Installation

On 2026-12-26 with the finished package, built on Ubuntu 24.04 like the release, in fresh x86_64 guests:

| System                                   | Kernel         | OpenZFS          | `tests/package.sh` | Proof |
| ---------------------------------------- | -------------- | ---------------- | ------------------ | ----- |
| Debian 13                                | 6.12.122+deb13 | 2.3.9-0+deb13u1  | passed             | 11/11 |
| Ubuntu 26.04                             | 7.0.0-48       | 2.4.1-1ubuntu5.1 | passed             | 11/11 |
| Debian 13 with the Proxmox VE 9 packages | 7.0.14-36-pve  | 2.4.4-pve1       | passed             | 11/11 |

All twelve guest scenarios `e2e-*` passed on the same three systems. After them and the proof only the hint to `zino.socket` was added, which `serve` prints right before a failed start. `just check`, the script on the Proxmox kernel, the proof of the held port on Debian and the two broken updates ran with it.

**Not proven:** an installed Proxmox VE 9, which has no `sudo` and brings its own services, arm64, and the package job on a GitHub runner. Its commands passed one by one on a clean Ubuntu 24.04, as an account with `sudo`.

**Script** is `tests/package.sh` in a cloud image without ZFS, Samba and NFS server, on the Proxmox kernel in the lab image that has all three. **Proof** is a browser with a real pool and a second machine that reads the shares over SMB and NFS. Its script is not in the repository.

| Scenario                         | Test                                                                                                                                   |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| Fresh system                     | Script, proof with a reboot                                                                                                            |
| Without Samba, NFS server or ZFS | Script: `apt` only suggests them                                                                                                       |
| Account name in use              | Script with a person's account and with a login shell                                                                                  |
| First sign-in                    | Proof as `root` and as a member of `sudo`; a viewer changes nothing                                                                    |
| Service account                  | Proof, also with an account without a role and a wrong password                                                                        |
| Grant a dataset and its shares   | Proof: snapshot and NFS export of the granted dataset, no such button beside it                                                        |
| Name with a space                | Proof with a snapshot of `tank/my data`                                                                                                |
| Wrong option                     | Script: the helper stays stopped and the web interface answers. Open session and refused sign-in: guest `e2e-sign-in` without a helper |
| Pool imported later              | Proof: snapshot right after the import, same helper process                                                                            |
| Update during a native write     | Proof with a held `zfs snapshot`: it completes, another write is refused as busy. The update took 65 to 67 seconds                     |
| Update during a long copy        | Proof with a real copy of 900 MB: update, removal and purge refused, same processes, all files equal                                   |
| Downgrade                        | Proof: settings and history kept                                                                                                       |
| Port during an update            | Script: more than 1000 attempts of another account, none successful                                                                    |
| Remove and reboot                | Proof: shares reachable, no process, unit or listener of Zino, native settings, accounts and datasets unchanged                        |
| Install again                    | Script for the settings, proof for the history                                                                                         |
| Purge                            | Script and proof                                                                                                                       |
| Port still in use                | Proof: `Address already in use` in the status, `zino.socket` named in the log, then all units start by themselves                      |
| Shares from before               | Proof                                                                                                                                  |

An update that breaks off while unpacking loses no settings, account or history, and the page stays reachable. Both cases ran on Debian 13:

- **Disk full:** the old version stays installed. The helper starts again at once, the web interface keeps running, and people can sign in.
- **dpkg killed:** the helper stays stopped, so nobody can sign in, and `dpkg --configure -a` changes nothing. Starting `zino-helper` by hand brings the sign-in back, installing the package again repairs everything.

The examples of the guide for nginx and Caddy ran as they are, except for the certificate. Live values arrived for 80 seconds without an interruption, and nginx answered 8 of 12 sign-ins at once with 429.

**Idle memory** two minutes after the reboot, nobody signed in, one pool with a few datasets, resident set and private part of it:

| System         | `zino`          | `zino-helper`   |
| -------------- | --------------- | --------------- |
| Debian 13      | 8.0 MB (1.1 MB) | 7.1 MB (0.5 MB) |
| Ubuntu 26.04   | 8.6 MB (1.1 MB) | 7.8 MB (0.5 MB) |
| Proxmox kernel | 8.3 MB (1.2 MB) | 7.4 MB (0.5 MB) |

A minute after use both together stayed below 23 MB. The binary has 9.8 MB.
