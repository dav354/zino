# Evidence

Maps each scenario to its tests. **Guest** ran in a disposable Debian 13 VM, **fixture** replays a recording of one, **browser** uses the invented NAS.

## 1. See shares

| Scenario                         | Test                                                                                                                                  |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| Shares from several sources      | Guest `shares`, fixture `every_source_of_the_guest_is_told_apart`, browser `shares.spec.js`                                           |
| Saved but not active             | Guest `shares`, fixture `changes_past_the_server_show_in_the_state`, guest `e2e-explorer` for an unsaved export                       |
| Missing packages                 | Fixture only: `a_host_without_file_servers_never_mentions_shares`                                                                     |
| Foreign content in an owned file | Two definitions of one share: fixture `every_source_of_the_guest_is_told_apart`. Unknown content follows with the writer in section 2 |

The check of 2026-12-24 ran with Debian 13, Samba 4.22.11, nfs-utils 2.8.3 and OpenZFS 2.3.9. `sharesmb` shows as unknown, because its files are readable only by root and the group `sambashare`.

## 2. NFS exports and the draft

Guest `e2e-nfs` uses a client with its own address in a network namespace of the same guest. [Section 4](#4-reboot-and-a-second-machine) uses a second machine.

| Scenario                                 | Test                                                                                                                     |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| Foreign content in an owned file         | Guest `e2e-nfs`, `a_hand_edit_of_the_own_file_is_not_called_managed`                                                     |
| Visible draft                            | `an_export_waits_in_the_draft_until_it_is_applied`, `a_discarded_draft_never_reaches_the_host`, browser `shares.spec.js` |
| File changed meanwhile                   | Guest `e2e-nfs`, `a_file_that_changed_meanwhile_leads_to_a_new_review`                                                   |
| Foreign edits become active              | Guest `e2e-nfs`, `an_export_waits_in_the_draft_until_it_is_applied`                                                      |
| Export not accepted                      | Guest `e2e-nfs` with a name that does not resolve, `a_client_the_server_skips_is_named_and_the_draft_stays`              |
| Unmounted filesystem                     | Guest `e2e-nfs` over NFS, by unloading the key                                                                           |
| Mounted again                            | Guest `e2e-nfs` over NFS, by loading the key                                                                             |
| Descendants                              | Guest `e2e-nfs`                                                                                                          |
| Programs of clients, default and allowed | Guest `e2e-nfs` with a mounted child, `programs_of_clients_work_here_only_on_request`                                    |
| Their properties cannot change           | `files_of_clients_lose_their_rights_before_the_export_starts`, `a_filesystem_that_keeps_its_programs_is_not_exported`    |
| Unlock a shared filesystem               | Guest `e2e-nfs`                                                                                                          |
| Destroy a shared filesystem              | Guest `e2e-nfs`, `an_exported_filesystem_is_not_destroyed`                                                               |
| Existing helper command                  | `a_helper_without_the_grant_explains_how_to_get_it`                                                                      |
| Dataset outside the grant                | `a_helper_without_the_grant_explains_how_to_get_it`, helper tests in `suite/helper/shares.rs`                            |
| Shares grant without datasets            | Command line tests in `crates/zino/src/main.rs`                                                                          |

## 3. SMB shares and accounts

Guest `e2e-smb` uses `smbclient` as two accounts from a network namespace, like `e2e-nfs`.

| Scenario                                       | Test                                                                                                       |
| ---------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| Missing include, without a scenario of its own | Guest `e2e-smb`, `a_share_that_cannot_work_is_refused_in_the_form`                                         |
| Samba would not start                          | Guest `e2e-smb` with the include in the middle of `[global]`, `an_unusable_configuration_replaces_nothing` |
| Read and write                                 | Guest `e2e-smb`, `a_new_share_goes_through_form_draft_and_review`                                          |
| Unmounted filesystem, mounted again            | Guest `e2e-smb` over SMB                                                                                   |
| Name used elsewhere                            | `a_share_that_cannot_work_is_refused_in_the_form`                                                          |
| Filesystem permissions forbid it               | Guest `e2e-smb`, `a_new_share_goes_through_form_draft_and_review`                                          |
| Removed share in use                           | Guest `e2e-smb` with a connected client, `a_changed_share_names_who_loses_the_connection`                  |
| Foreign content in an owned file               | Guest `e2e-smb`, `zinos_samba_file_decides_what_is_managed`                                                |
| Set a password                                 | Guest `e2e-smb`, which also searches the logs and the journal for it, browser `shares.spec.js`             |
| Weak or empty password                         | `an_unusable_password_changes_nothing`, `an_unacceptable_request_runs_nothing`                             |
| System account                                 | `an_unacceptable_request_runs_nothing`                                                                     |

## 4. Reboot and a second machine

On 2026-12-24 by hand, with one virtual machine as the server and another as the client. The server never had Zino installed. It held `/etc/samba/zino.conf` and `/etc/exports.d/zino.exports` in the form that Zino writes, with one mounted and one locked encrypted filesystem in each. The client asked before and after a reboot of the server and got the same answers.

Debian 13 (OpenZFS 2.3.9, Samba 4.22.11), Ubuntu 26.04 (OpenZFS 2.4.1, Samba 4.23.6) and Proxmox VE 9.3 passed as the server:

- Over SMB, one account reads and writes, one only reads, and one without a Samba entry is refused.
- Over NFS, the owner of the directory writes, another account and root do not.
- The locked filesystem is refused over both protocols, also after the reboot.
