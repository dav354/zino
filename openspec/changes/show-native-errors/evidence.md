# Evidence

| Scenario           | Test                                                                                                                                                                                                                        |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Unforeseen refusal | `host::a_failed_write_says_why_as_plain_text`, `suite::maintenance::a_native_failure_shows_the_observed_state_without_success`, `workflow.spec.js`, `mountpoint.spec.js` and `keys.spec.js` with the text of the real `zfs` |
| Helper killed      | `host::a_write_outlives_its_helper_and_keeps_the_lock_until_it_ends`, `interruption.spec.js`                                                                                                                                |
| Hostile text       | `native::tests::only_the_characters_that_control_a_terminal_are_left_out`, `suite::maintenance::a_native_failure_shows_the_observed_state_without_success`, `workflow.spec.js`                                              |
| Passphrase         | `host::a_command_that_reads_a_secret_says_nothing`, `suite::helper::keys::a_failed_key_command_says_nothing_but_the_others_do`, `keys.spec.js`                                                                              |
| Very long text     | `host::a_very_long_text_neither_stops_the_command_nor_the_helper`                                                                                                                                                           |

Work on files keeps its text in the job: `suite::files::a_failed_copy_leaves_the_original_writable_in_its_place`, `jobs::tests::a_text_that_does_not_fit_the_record_is_left_out_of_it`. Only a failed command may bring a text: `suite::helper::reply::only_a_failed_command_says_something`.

Fixture only: hostile text, 10 MiB of it, a command that fails while the file has no place, and a key file that cannot be used.

All browser scenarios passed in a Debian guest, `e2e-interruption`, `e2e-keys` and `e2e-mountpoint` also in Ubuntu and Proxmox VE. Open: the text in the history, which needs the journal entries of [record history](../record-history/proposal.md).
