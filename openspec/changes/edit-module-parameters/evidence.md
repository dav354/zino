# Evidence

"Guest" is the scenario `parameters` in a disposable Debian 13, Ubuntu 26.04 and Debian with the kernel and ZFS packages of Proxmox VE 9; its reports are the fixtures. "Browser" runs on the invented NAS with the Debian report.

## Parameters and their sources

| Scenario                | Proof                                                                                                                                                            |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Two files               | Guest, with `zfs.conf`, `zfs-more.conf`, `zfs-most.conf` and a hidden file, read by `crates/core/tests/parameters.rs`. `zino.conf` itself follows with section 2 |
| Saved but not running   | The same reports, and `the_host_lists_every_parameter_and_what_sets_it`                                                                                          |
| A limit that is ignored | Unit test only: `a_limit_that_zfs_does_not_use_is_marked`                                                                                                        |
| Unclear sources         | Unit test only: `the_command_line_comes_last_and_an_unexplained_value_names_no_place`. The warning in the review follows with section 2                          |

Without a helper: the workspace tests of the page start none. Search with and without scripts: `tests/e2e/workspace/host.spec.js`.
