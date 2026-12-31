# Evidence

| Scenario                         | Test                                                                                                                                                                                                                   |
| -------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Helper does not start            | Guest `e2e-support` with `--share` instead of `--shares`                                                                                                                                                               |
| ZFS module not loaded            | Guest, with a module that cannot be loaded: the first `zfs` of any account loads a missing one                                                                                                                         |
| Account without rights           | Guest, as a bystander; root is refused and told what to run                                                                                                                                                            |
| Hanging pool                     | Host tests only: `a_command_that_hangs_is_named_and_holds_up_nothing_else` with a slow query, `a_host_where_nothing_works_still_gives_a_report`. Each command ends after ten seconds, and there are two rounds of them |
| Same thing twice                 | `one_dataset_has_one_placeholder_everywhere`; guest, in the options and the log                                                                                                                                        |
| Name inside a word, unknown name | `lines_of_the_log_keep_their_sense_without_names`; property tests with generated names and paths                                                                                                                       |
| Nothing hidden from the operator | Guest                                                                                                                                                                                                                  |
| No name in the report            | `the_report_names_nothing_and_still_says_what_is_wrong` with every dataset of the invented NAS; guest                                                                                                                  |

The fuzz target `report` ran 2.3 million inputs in five minutes without a finding.
