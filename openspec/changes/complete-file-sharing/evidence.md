# Evidence

Maps each scenario to its tests. **Guest** ran in disposable virtual machines, **browser** uses the invented NAS, every other name is a Rust test. Clients in `e2e-smb` and `e2e-nfs` have their own address in a network namespace of the guest.

On 2026-12-25 all 18 guest scenarios passed on Debian 13, Ubuntu 26.04 and Proxmox VE 9. `e2e-nfs` needed a correction on Proxmox VE: its steps restarted the NFS server six times within ten seconds, which systemd refuses. Zino then reports that the former settings did not come back completely.

## Mountpoint

| Scenario            | Test                                                                                                                                       |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| A free path         | Guest `e2e-mountpoint`, `a_filesystem_moves_and_inherits_again`, `a_new_filesystem_can_have_a_path_of_its_own`, browser `workflow.spec.js` |
| A path in use       | Guest `e2e-mountpoint`, `a_path_that_cannot_be_used_leads_back_to_the_form`, `the_helper_has_the_last_word`                                |
| A shared filesystem | Guest `e2e-mountpoint` with a shared child                                                                                                 |
| Children            | Guest `e2e-mountpoint`, `a_filesystem_moves_and_inherits_again`                                                                            |
| A busy filesystem   | Guest `e2e-mountpoint` with an open file                                                                                                   |

## SMB options

| Scenario                     | Test                                                                                                                                                                                                                                        |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A former version             | Guest `e2e-smb`: `smbclient` reads the current, a changed and a deleted file and cannot write to the snapshot                                                                                                                               |
| Snapshots that do not fit    | Guest `e2e-smb` for names without a time, `former_versions_do_not_reach_into_other_filesystems`, `guests_versions_and_mac_clients_come_with_their_consequences`                                                                             |
| A pattern of one's own       | `only_a_pattern_that_a_name_could_have_is_written`, `wrong_options_are_explained_in_the_form`                                                                                                                                               |
| Time Machine                 | Guest `e2e-smb` sets the target and names the missing `avahi-daemon`. The announcement `_adisk._tcp` appears in the logs of all three systems, but the test only prints it. No Mac took part, and nothing filled the target up to its limit |
| One switch                   | Guest `e2e-smb`, `a_share_joins_a_draft_that_switches_the_options_for_mac_clients`, `guests_versions_and_mac_clients_come_with_their_consequences`, browser `shares.spec.js`                                                                |
| A target without its options | `guests_versions_and_mac_clients_come_with_their_consequences`, `wrong_options_are_explained_in_the_form`                                                                                                                                   |
| A guest                      | Guest `e2e-smb`: a client without an account reads `media`, cannot write there and does not get into `photos`                                                                                                                               |
| Samba refuses guests         | `guests_versions_and_mac_clients_come_with_their_consequences` only                                                                                                                                                                         |

## NFS server

| Scenario                           | Test                                                                                                                                                                           |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| New settings                       | Guest `e2e-nfs` compares three settings with the kernel and names a client with NFS 4.0, `versions_and_threads_change_with_a_restart_after_a_review`                           |
| Settings that do not come into use | Guest `e2e-nfs` with a file that the kernel ignores, `the_former_settings_return_if_the_new_ones_do_not_count`, `a_server_that_ignores_new_settings_gets_the_former_ones_back` |
| A change by hand                   | Guest `e2e-nfs`, `settings_that_cannot_count_are_refused_in_the_form`                                                                                                          |
| A value from another file          | Guest `e2e-nfs`, `settings_that_cannot_count_are_refused_in_the_form`                                                                                                          |
| One client                         | Guest `e2e-nfs` with NFS 3, 4.0 and 4.2, `connected_clients_load_after_the_page`                                                                                               |
| No answer                          | `without_the_grant_the_page_only_says_so`, `connected_clients_load_after_the_page`                                                                                             |

## Ways in

| Scenario                               | Test                                                                                                                                                       |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Options that Zino cannot express       | Tests in `crates/core/src/share`, `an_export_of_another_file_is_taken_over_once_it_is_gone`                                                                |
| Settings that can hold a secret        | Tests in `crates/core/src/share`                                                                                                                           |
| Both definitions, after the removal    | Guest `e2e-nfs` and `e2e-smb`, `an_export_of_another_file_is_taken_over_once_it_is_gone`, `a_samba_share_of_another_file_is_taken_over_once_it_is_gone`    |
| The share fails                        | Guest `e2e-smb` with an include that Samba reads too early, `a_refused_share_names_what_is_done`                                                           |
| The new filesystem differs             | `what_differs_from_the_review_never_runs` only                                                                                                             |
| Other changes wait in the draft        | `a_waiting_draft_is_never_applied_along`                                                                                                                   |
| Created with permissions and one share | Guest `e2e-smb` as two accounts. An export from this form ran on the invented NAS only: `one_review_creates_grants_and_shares`, browser `workflow.spec.js` |
