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
