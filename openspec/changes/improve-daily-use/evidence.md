# Evidence

"Guest" is Debian 13. "Browser" is `tests/e2e/workspace` on the invented NAS, in Chromium and Firefox. "Socket and pages" are the tests in `crates/zino/tests/suite` with the same NAS.

| Scenario                                          | Proof                                                                                                              |
| ------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| A disk with findings and a degraded pool          | Browser: `the dashboard names what needs attention`; pages: `the_dashboard_lists_what_needs_attention_with_a_link` |
| A source fails                                    | Pages only: `the_dashboard_says_what_it_could_not_read`                                                            |
| Nothing to report                                 | Not tested: the invented NAS always has something to report                                                        |
| Online with findings                              | Pages: `a_pool_names_the_disks_that_smart_speaks_against`; Browser                                                 |
| Cancel a review from the menu                     | Browser: `Escape closes a menu, and the focus stays where the work was`                                            |
| Small window                                      | Browser, 390 × 844 and 720 × 450                                                                                   |
| Theme in new tabs                                 | Browser: `display defaults survive invalid storage`                                                                |
| Path from a file manager, path that leads nowhere | Guest `e2e-lifecycle`, without JavaScript; pages                                                                   |
| Dataset with children                             | Pages: `a_rollback_names_the_children_that_stay_and_the_safer_ways`                                                |
| Name of this minute is taken                      | Pages                                                                                                              |
| Not a power of two, one wrong size                | Pages; Browser for the name                                                                                        |
| Write to a directory of root                      | Guest `e2e-smb`: alex writes through the share, the file that was there keeps its mode; Browser                    |
| Left out or not allowed                           | Pages: `a_missing_permission_is_a_warning_with_a_link`; Browser                                                    |
| A new share                                       | Pages: `a_share_names_its_addresses_and_can_be_added_from_the_page_of_all`; Browser                                |
| Two changes, destroyed dataset                    | Pages: `one_change_leaves_the_draft_and_the_others_stay`, `a_destroyed_dataset_does_not_block_the_draft`           |
| Draft of somebody else                            | Pages and Browser with one account only: the question names who worked on it                                       |
