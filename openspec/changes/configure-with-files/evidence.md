# Evidence

| Scenario                                                                    | Test                                                                                                         |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| Choice of a person, each key by itself                                      | `config::tests::each_key_counts_by_itself_and_the_person_wins`                                               |
| Unknown theme, broken file                                                  | `config::tests::a_wrong_line_is_named_and_the_rest_counts`                                                   |
| File edited by hand                                                         | `config::tests::a_change_touches_one_value`, `system::settings::tests::a_change_keeps_the_text_and_the_mode` |
| Changed meanwhile, back to the default                                      | `suite::settings::each_person_has_a_file_and_a_viewer_too`                                                   |
| Default of the host, choice of a person, second browser, before the sign-in | `suite::settings::pages_arrive_with_the_settings_of_the_person`                                              |
| Errors in a file, on the page                                               | `suite::settings::the_page_names_what_does_not_count_and_what_was_not_saved`                                 |
| Home not reachable                                                          | `suite::settings::without_a_home_the_settings_of_the_host_count`                                             |
| Nothing in the browser, without scripts, largest text                       | `appearance.spec.js`                                                                                         |
| Favorites, parameter that does not exist here                               | `suite::settings::favorites_stand_above_the_other_parameters`, `parameters.spec.js`                          |
| Viewer                                                                      | `roles.spec.js`, `suite::sign_in::every_route_that_changes_something_refuses_a_viewer`                       |
| Unknown key                                                                 | `config::tests::a_message_holds_only_known_values`                                                           |

Fixture only: none of these tests changes to another account. That the thread really has only the rights of the person is still to be shown in a guest (2.3), as are the link to a foreign file, a foreign owner and the kill in between.
