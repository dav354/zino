# Dataset lifecycle evidence

## Scope so far

2.1: dependencies on the dataset page. 2.2: one plan store and typed confirmation. The [native probe](../../../tests/vm/README.md#dataset-lifecycle-for-03) showed that origins, clones, holds and snapshot space are readable without privileges. The exact query `zfs get -jp -t filesystem,volume,snapshot -d 1 guid,origin,clones,userrefs,usedbysnapshots,encryptionroot -- DATASET` has not run in the guest yet; the guest acceptance in 2.8 must check it.

## zfs-inventory

| Scenario                        | Evidence so far                                                                                                                                                                                                                                                                                  |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Clone and hold created over SSH | Fixture only: `clones_holds_and_snapshot_space_appear_without_a_helper` in [datasets.rs](../../../crates/zfsui/tests/datasets.rs) shows the hold count and clone per snapshot, snapshot space and the clone's origin, built from records the probe captured. The destroy preview follows in 2.4. |
| Unreadable dependency           | Fixture only: `unreadable_or_foreign_dependencies_are_unknown_not_absent` covers a denied reading, a replaced dataset and a reading without the selection; holds then show as unknown. Refusing destructive previews follows in 2.4.                                                             |

## explorer-access

| Scenario                      | Evidence so far                                                                                                                                                                                                                                                                                                                          |
| ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Wrong or missing confirmation | Unit only: `an_irreversible_plan_needs_the_exact_name` in [plans.rs](../../../crates/zfsui/src/web/plans.rs) rejects a missing, shortened, padded or differently cased name and uses the plan up. On a mismatch Apply shows a fresh review without the typed text. The router test follows with the first irreversible operation in 2.4. |
| Stale destructive plan        | Apply re-plans after the name matches, as for every dataset change; a fresh review asks for the name again. Router test with 2.4.                                                                                                                                                                                                        |

`plans_are_single_use_session_bound_and_expire` covers the store now shared by maintenance and dataset plans; the existing router tests for both still pass unchanged.

## Checks

- After 2.2, `just check`: 221 Rust tests and all 15 OpenSpec items passed.
- After 2.1, `just fmt`, `just check` and `git diff --check`: 219 Rust tests and all 15 OpenSpec items passed. Nix omitted aarch64 Linux.
