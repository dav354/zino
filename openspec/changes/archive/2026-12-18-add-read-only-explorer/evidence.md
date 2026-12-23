# Scenario evidence

Evidence for the [specs](specs/) of this change, recorded before review. Each run used Debian 13 (kernel `6.12.122+deb13-amd64`), OpenZFS `2.3.9-0+deb13u1` from `contrib`, `libpam-modules` 1.7.0-5 and `rustc-web` 1.96.0 in a disposable x86_64 guest. Fixture and router tests run anywhere with `just check`. Nothing here establishes support for other releases.

| Source                    | Command                                                   | Last result                                                           |
| ------------------------- | --------------------------------------------------------- | --------------------------------------------------------------------- |
| Rust tests                | `just check`                                              | 79 passed                                                             |
| Local demo                | `playwright test --config tests/e2e/playwright.config.js` | 2 passed                                                              |
| Guest inventory capture   | `tests/vm/capture.sh`                                     | report and fixture checks passed                                      |
| Guest PAM and HTTP access | `tests/vm/capture.sh pam`                                 | 8 binding and 7 access checks passed                                  |
| Guest end to end          | `tests/vm/capture.sh e2e`                                 | 13 passed, six harness steps, no drift or changed files between steps |

GitHub Actions has not run yet (task 1.4). Kinds of evidence: **G** guest run against real OpenZFS or PAM, **F** captured or synthetic fixtures through the Rust code, **L** local browser.

## host-discovery

| Scenario                                 | Evidence                                                                                                                                                                                                                                                                                                                          |
| ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Different installed and running versions | F: [`versions_are_independent_…`](../../../../crates/zino/tests/suite/discovery.rs), [`differing_tool_and_module_versions_…`](../../../../crates/zino/tests/suite/web.rs). The guest reported matching versions, so no mismatch was observed for real.                                                                            |
| Partial CLI support                      | F: [`optional_failures_are_local_…`](../../../../crates/zino/tests/suite/discovery.rs), [`a_failed_section_keeps_the_others_…`](../../../../crates/zino/tests/suite/web.rs), [synthetic `zfs get -j` rejection](../../../../tests/fixtures/synthetic/). OpenZFS 2.3.9 supports every query, so a real rejection was not observed. |
| Missing access is not missing support    | G: [denied probes](../../../../tests/vm/README.md#inventory-queries), `deny` step. F: [`only_explicit_diagnostics_…`](../../../../crates/zino/tests/host.rs).                                                                                                                                                                     |
| Two pools on one host                    | G: inventory capture with `tank` and `archive`. F: [`every_probe_runs_once_…`](../../../../crates/zino/tests/suite/discovery.rs), [`the_pool_page_shows_…_its_own_feature_flags`](../../../../crates/zino/tests/suite/web.rs).                                                                                                    |
| Feature not yet active                   | G: `feature@large_blocks` is `enabled` on `tank`. F: [`unfamiliar_feature_evidence_…`](../../../../crates/zino/tests/suite/discovery.rs).                                                                                                                                                                                         |
| No imported pools                        | G: empty capture, `empty` step. F: [`empty_host_keeps_versions_…`](../../../../crates/zino/tests/suite/discovery.rs).                                                                                                                                                                                                             |

## zfs-inventory

| Scenario                          | Evidence                                                                                                                                                                                                                                                                   |
| --------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Degraded mirror                   | G: `inventory` step compares member states and byte counts with root. F: [`degraded_mirror_keeps_…`](../../../../crates/zino/tests/suite/discovery.rs).                                                                                                                    |
| Discovery error                   | G: `deny` step. F: [`failed_observations_never_signal_empty_inventory`](../../../../crates/core/tests/pools.rs), [`a_failed_reading_is_an_error_…`](../../../../crates/zino/tests/suite/web.rs), [`without_either_listing_…`](../../../../crates/zino/tests/suite/web.rs). |
| Inherited and local properties    | G: `inventory` step compares compression sources with root. F: [`dataset_pages_label_property_origins_…`](../../../../crates/zino/tests/suite/web.rs), [`inheritance_requires_a_real_ancestor_…`](../../../../crates/zino/tests/suite/discovery.rs).                       |
| A volume and an unavailable mount | G: `inventory` step checks the zvol size and mount state of every filesystem. F: [`filesystems_and_volumes_…`](../../../../crates/zino/tests/suite/discovery.rs).                                                                                                          |
| External change                   | G: `change` step over the harness, then Refresh. F: [`a_refresh_observes_external_changes_…`](../../../../crates/zino/tests/suite/discovery.rs).                                                                                                                           |

## explorer-ui

| Scenario             | Evidence                                                                                                                                                                                              |
| -------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Healthy pool summary | G: `browser, API and guest agree on the pool`.                                                                                                                                                        |
| Partial inventory    | F only: [`a_failed_section_keeps_the_others_…`](../../../../crates/zino/tests/suite/web.rs), [`without_either_listing_…`](../../../../crates/zino/tests/suite/web.rs).                                |
| Inspect a dataset    | G: tree navigation and the `inventory` step. F: [`dataset_pages_label_…`](../../../../crates/zino/tests/suite/web.rs), [`stale_datasets_never_borrow_…`](../../../../crates/zino/tests/suite/web.rs). |
| Selection disappears | G: `remove` step. F: [`a_vanished_selection_is_explained_…`](../../../../crates/zino/tests/suite/web.rs).                                                                                             |
| Demo navigation      | L: demo navigation (`tests/e2e/demo.spec.js`, removed in 8cacb84). F: [`demo_pages_stay_synthetic_…`](../../../../crates/zino/tests/suite/web.rs).                                                    |
| Refresh failure      | G: `deny` and `allow` steps. F: [`a_failed_refresh_keeps_the_last_reading_…`](../../../../crates/zino/tests/suite/web.rs), [`the_pool_summary_shares_…`](../../../../crates/zino/tests/suite/web.rs). |
| Host with no pools   | G: `empty` step. F: [`an_empty_host_is_not_an_error`](../../../../crates/zino/tests/suite/web.rs).                                                                                                    |

## explorer-access

| Scenario                       | Evidence                                                                                                                                                                                                                                  |
| ------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Existing authorized Linux user | G: sign-in as `alice`, no changed files under `/etc`, `/home/alice` or `/usr/local`.                                                                                                                                                      |
| Rejected or unavailable login  | G: [PAM binding and HTTP access](../../../../tests/vm/README.md#http-access-with-real-pam), wrong password in the browser, no password in the journal or server log.                                                                      |
| Expired or missing session     | G: idle, absolute and logout checks with real PAM, sign-out in the browser. F: [session tests](../../../../crates/web/src/session.rs).                                                                                                    |
| Direct write request           | G: write attempts in the browser. F: [`write_attempts_are_refused_…`](../../../../crates/zino/tests/suite/web.rs).                                                                                                                        |
| Invalid native target          | F: option-like and unknown targets return 404 after the same six fixed queries ([`a_vanished_selection_…`](../../../../crates/zino/tests/suite/web.rs)), [`fixed_queries_match_the_debian_guest`](../../../../crates/zino/tests/host.rs). |
| Explicit port                  | G: port 18080. L: port 18082. F: [startup tests](../../../../crates/zino/src/main.rs).                                                                                                                                                    |
| Invalid mode or options        | F: [startup tests](../../../../crates/zino/src/main.rs).                                                                                                                                                                                  |
| Demo on a developer machine    | L: demo tests (`tests/e2e/demo.spec.js`, removed in 8cacb84), `strace` run. F: [`demo_has_no_login_session_…`](../../../../crates/zino/tests/suite/web.rs).                                                                               |

## Promises worth testing

From the [vision](../../../../VISION.md#promises-worth-testing), as far as 0.1 reaches:

- **Existing systems first:** `serve` reads imported pools without importing, adopting or writing. No storage or file changes occurred while only Zino ran.
- **Offline by default:** All assets are embedded and the CSP blocks other sources. The demo `strace` showed no outgoing connection. `serve` was not traced for connections.
- **Removal is safe**, foreground only: stopping the process ends the explorer. It created no account, unit or file in the checked locations. Installation and reboot checks belong to later releases.

The other promises need shares, tasks, change plans or integrations and do not apply yet.
