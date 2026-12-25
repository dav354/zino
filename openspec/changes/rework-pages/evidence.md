# Evidence

Maps each scenario to its tests. **Browser** uses the invented NAS. No guest has run with this change yet: the guest suites `e2e-explorer` and `e2e-maintenance` are adapted, and the latter now also expects the temperature of an emulated disk on the pool page.

| Scenario                                      | Test                                                                                                                                                            |
| --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| First visit                                   | `temperatures_follow_the_page_and_ask_each_disk_once`, browser `metrics.spec.js`                                                                                |
| Visit again                                   | `temperatures_follow_the_page_and_ask_each_disk_once`, `a_reading_counts_for_ten_minutes`                                                                       |
| Nothing to show                               | `temperatures_need_a_session_and_a_helper`, `temperatures_follow_the_page_and_ask_each_disk_once`                                                               |
| Disk with a record                            | `the_record_of_a_disk_starts_with_its_first_value`, `a_disk_shows_the_temperatures_it_recorded`, browser `metrics.spec.js`. Fixture only: no real disk was read |
| Another time zone, times without scripts      | Browser `appearance.spec.js`                                                                                                                                    |
| Different groups, never redundant             | Tests in `crates/core/src/redundancy.rs` and `crates/web/src/view/redundancy.rs`                                                                                |
| Disk lost                                     | `the_dashboard_says_how_many_disks_may_fail`, `the_pool_page_lists_every_device_with_its_role_and_kind`                                                         |
| Resilver                                      | `a_running_resilver_takes_its_disks_out_of_the_count` with an edited recording of Proxmox VE 9.3                                                                |
| Load of a pool, load of single devices        | Browser `metrics.spec.js`                                                                                                                                       |
| Dashboard without scripting                   | Browser `metrics.spec.js`                                                                                                                                       |
| Many disks, long device names, sorted devices | Browser `disks.spec.js`, `only_groups_with_trouble_start_open_in_a_large_pool`                                                                                  |

The space of a snapshot comes from `zfs list -o name,guid,used`. Its output is not recorded in a guest yet; a reading that fails shows as unknown.
