# Evidence

Section 3, muting a warning, is not built yet. The guest scenario `e2e-missing` passed on Debian 13, Ubuntu 26.04 and Debian 13 with the kernel and OpenZFS of Proxmox VE 9, with virtual disks only. No real disk was pulled.

| Scenario                                             | Test                                                                                                               |
| ---------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| One of three pools after a restart                   | Guest `e2e-missing`; pages: `a_restart_remembers_pools_that_no_page_showed`; browser: `workspace/missing.spec.js`  |
| Pools could not be read, pool returns                | Pages: `a_missing_pool_is_named_until_it_returns`; another name: `a_missing_pool_stays_known_until_it_returns`     |
| New GUID                                             | Guest, with `zpool reguid`; unit: `a_new_guid_is_the_same_pool_only_with_a_former_disk`                            |
| Another pool with the name                           | Unit only: the same test                                                                                           |
| Backup on USB, not hidden                            | Pages: `a_pool_may_come_and_go_or_be_forgotten`; browser                                                           |
| Viewer                                               | Pages: `a_viewer_sees_a_missing_pool_and_cannot_silence_it`, `every_route_that_changes_something_refuses_a_viewer` |
| Damaged file                                         | Pages: `a_restart_remembers_pools_that_no_page_showed`; unit: `the_file_comes_back_and_a_damaged_one_is_refused`   |
| Full disk                                            | Unit: `a_failed_save_keeps_the_former_file`, for the code shared with the metric history; guest `e2e-service`      |
| Idle disks                                           | Guest, by the counters of the kernel for both disks of an idle pool around a start of the service                  |
| Share: pool not imported, dataset destroyed over SSH | Unit: `a_problem_says_whether_a_share_is_open_closed_or_lost`                                                      |
| Dead disk                                            | Guest, with a disk removed from its bus; pages: `a_dead_disk_keeps_its_serial_number`                              |
| Another disk under the former name                   | Unit only: `a_dead_disk_keeps_its_identity_and_a_replaced_one_is_forgotten`                                        |
| Never seen                                           | Pages: `a_dead_disk_keeps_its_serial_number`                                                                       |
