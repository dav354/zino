# Evidence

"Guest" is the scenario `parameters` in a disposable Debian 13, Ubuntu 26.04 and Debian with the kernel and ZFS packages of Proxmox VE 9; its reports are the fixtures. "Module" is the browser scenario `e2e-module` on the same three, with `serve` and the helper as services and a pool that uses the module. A restart is there the module loaded again, because none of them starts from ZFS. "Helper" are the tests in `crates/zino/tests/suite/helper/parameters.rs`, through the real socket with ordinary files in place of those of the kernel. "Browser" runs on the invented NAS with the Debian report.

## Parameters and their sources

| Scenario                | Proof                                                                                                                                           |
| ----------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| Two files               | Guest, with `zfs.conf`, `zfs-more.conf`, `zfs-most.conf` and a hidden file, read by `crates/core/tests/parameters.rs`. Module, with `zino.conf` |
| Saved but not running   | The same reports, and `the_host_lists_every_parameter_and_what_sets_it`                                                                         |
| A limit that is ignored | Module, and `a_limit_that_zfs_does_not_use_is_marked`                                                                                           |
| Unclear sources         | Unit test only: `the_command_line_comes_last_and_an_unexplained_value_names_no_place`                                                           |

The installed service: `e2e-service` reads a meaning and a saved value under the sandbox of the unit. On 2026-12-26 a package built with `debian/rules` and installed in each of the three systems showed both as well, and from inside its unit neither `modprobe` nor `finit_module` could load a module. With `ProtectKernelModules=yes` both were missing.

Without a helper: the workspace tests of the page start none. Search with and without scripts: `tests/e2e/workspace/host.spec.js`.

## Reviewed changes

| Scenario                                | Proof                                                                                                                                                                                                                    |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Several parameters                      | Module; Browser `a value goes through the form, the draft and the review`. The boot image follows with section 3                                                                                                         |
| Another file has the last word          | Module, with `zz.conf`. The kernel command line only in Helper `a_host_that_differs_from_the_review_stays_as_it_is`                                                                                                      |
| A limit that the running module ignores | Module, above the memory; `limits_of_the_arc_are_fields_with_a_unit`, also with 64 MiB. The other bounds only in unit tests of `parameter/change.rs`                                                                     |
| Limit as a share of the memory          | `a_share_of_the_memory_is_saved_in_bytes`, `a_share_becomes_whole_mebibytes`, `a_limit_is_a_size_or_a_share`; `tests/e2e/workspace/host.spec.js` with and without scripts. No guest: the bytes sent are of the same kind |
| Reset                                   | Module; `a_value_runs_and_is_saved_after_its_review` with a value in another file                                                                                                                                        |
| Only shown                              | Module for the page; Helper `a_forged_request_changes_nothing` for the refusal                                                                                                                                           |

## Values are tried before they are saved

| Scenario                         | Proof                                                                                                                                                                                                            |
| -------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Refused value                    | Module, with `spa_slop_shift=99`, also after both limits of the ARC changed in either direction                                                                                                                  |
| Works only while the module runs | Module, with `zfs_vdev_raidz_impl=sse2` running; Helper `a_running_word_that_cannot_be_saved_still_returns` and `a_forged_request_changes_nothing`; `words_that_keep_zfs_from_loading_are_named_but_not_offered` |
| Nobody has tried it              | `words_that_keep_zfs_from_loading_are_named_but_not_offered`                                                                                                                                                     |
| Value with spaces                | Module, also after the module was loaded again                                                                                                                                                                   |
| Ignored value                    | Module                                                                                                                                                                                                           |
| Only at the next start           | Module, with `zfs_arc_average_blocksize`                                                                                                                                                                         |
| Slow module                      | Helper, with a parameter that answers after 21 and after 19 seconds                                                                                                                                              |
| Killed between two values        | Module: a write is held for 30 seconds and the helper killed. The page shows both values, and the next helper finishes them                                                                                      |

## Only a file of its own

| Scenario        | Proof                                                                                                                                       |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| Changed by hand | Module, between review and Apply, where the page already stops; Helper `a_host_that_differs_from_the_review_stays_as_it_is` for the refusal |
| Forged value    | Helper `a_forged_request_changes_nothing`; the fuzz targets `request` and `native`                                                          |
| Left-over file  | Module, with a link in its place; Helper `what_a_killed_helper_leaves_behind_is_no_obstacle`                                                |
| Zino is removed | Module: both services stopped and the module loaded again. Removing the package follows with 4.5                                            |

## The grant

Helper `only_a_granted_helper_that_may_write_changes_parameters`; Module names the missing option. A viewer: `every_route_that_changes_something_refuses_a_viewer`.

A host with ZFS as `/` only shows the parameters: `a_host_that_cannot_change_says_why` and Helper, both with an invented mount table.

## Measured by hand

On 2026-12-26 on all three systems, with 4 GiB of memory, by writing the value and then loading the module with it: `zfs_arc_max` of 64 MiB, ignored first and counting afterwards, and `zfs_dirty_data_max=0`, which becomes the default. No scenario repeats this.
