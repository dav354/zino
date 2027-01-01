# Evidence

`oidc` stands for `suite::oidc` in the [suite](../../../crates/zino/tests/suite/oidc.rs), `lab` for the [service with a real Keycloak and Authelia](../../../tests/oidc/service/service.spec.js), `guest` for `e2e-provider` on Debian, Ubuntu and Proxmox VE.

| Scenario                                                                | Test                                                                                                                                         |
| ----------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| No mapped group                                                         | `oidc::an_identity_without_a_mapped_group_gets_no_session` (missing, empty, another type), lab, guest                                        |
| Same address                                                            | The same, with `stranger` in the lab                                                                                                         |
| Altered response: state, nonce, verifier                                | `oidc::the_answer_counts_once_and_only_in_the_browser_that_asked`, `oidc::a_wrong_verifier_gets_no_token`, lab                               |
| Altered response: issuer, audience, time                                | `oidc::a_token_with_a_wrong_claim_opens_no_session`, `oidc::providers_are_not_mixed_up`, lab                                                 |
| Altered response: signature                                             | `oidc::a_token_that_the_key_did_not_sign_opens_no_session` (`none`, HMAC with the public key, another key), `zino_web::oidc::tests`, lab     |
| Altered response: the log                                               | lab, which reads the kind of fault in the log and looks for credentials and tokens in it                                                     |
| Key rotation                                                            | `oidc::a_new_key_is_found_but_not_searched_for_all_the_time`                                                                                 |
| Wrong clock                                                             | `zino_core::oidc::tests`, `oidc::a_token_with_a_wrong_claim_opens_no_session`                                                                |
| Provider on another site                                                | lab, `oidc::cookies_bind_one_browser_and_are_no_wider_than_needed`                                                                           |
| Place after the sign-in                                                 | `oidc::nothing_in_the_address_leads_elsewhere`                                                                                               |
| Provider down                                                           | `oidc::without_its_provider_nobody_gets_in_another_way`, lab, guest, `providers.spec.js`                                                     |
| Provider on this storage                                                | `oidc::recovery_on_the_host_works_without_anything_else`, guest without provider and helper                                                  |
| Expired                                                                 | `zino_system::recovery::tests::the_time_is_limited_and_ends`, `oidc::recovery_on_the_host_works_without_anything_else`, guest after a minute |
| Over the network                                                        | `oidc::recovery_on_the_host_works_without_anything_else`, `oidc::the_helper_cannot_open_a_recovery`                                          |
| Entry in the history                                                    | guest, which reads the entry from the journal                                                                                                |
| Name in plans and logs                                                  | `oidc::the_log_and_the_history_name_issuer_and_subject`                                                                                      |
| Same name                                                               | `oidc::an_identity_never_counts_as_the_account_of_the_same_name`, guest                                                                      |
| New name                                                                | `oidc::settings_belong_to_issuer_and_subject`, guest                                                                                         |
| Two providers                                                           | `oidc::settings_belong_to_issuer_and_subject`, `workflow::settings::tests::a_file_belongs_to_one_subject_of_one_issuer`                      |
| No place left                                                           | `oidc::above_the_limit_the_defaults_of_the_host_count`, `zino_system::people::tests`                                                         |
| Settings give no role, damaged and changed file                         | `oidc::a_file_for_settings_gives_no_role_and_is_not_overwritten`                                                                             |
| Mistakes in the file of the host, also a restriction in any wrong place | `config::sign_in::tests`, `oidc::the_commands_say_what_is_wrong`                                                                             |

Fixture only: key rotation, two providers at once, a wrong clock, the limit of files, and groups of another type. No real provider was asked outside the lab.

What the lab showed: Keycloak refuses a sign-in that asks for a scope `groups` unless somebody creates one, and Authelia puts the groups into the ID token only with a claims policy. The default scopes therefore are `openid` and `profile`.
