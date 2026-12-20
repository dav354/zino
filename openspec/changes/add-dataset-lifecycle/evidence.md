# Dataset lifecycle evidence

## Scope so far

2.1: dependencies on the dataset page. The [native probe](../../../tests/vm/README.md#dataset-lifecycle-for-03) showed that origins, clones, holds and snapshot space are readable without privileges. The exact query `zfs get -jp -t filesystem,volume,snapshot -d 1 guid,origin,clones,userrefs,usedbysnapshots,encryptionroot -- DATASET` has not run in the guest yet; the guest acceptance in 2.8 must check it.

## zfs-inventory

| Scenario                        | Evidence so far                                                                                                                                                                                                                                                                                  |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Clone and hold created over SSH | Fixture only: `clones_holds_and_snapshot_space_appear_without_a_helper` in [datasets.rs](../../../crates/zfsui/tests/datasets.rs) shows the hold count and clone per snapshot, snapshot space and the clone's origin, built from records the probe captured. The destroy preview follows in 2.4. |
| Unreadable dependency           | Fixture only: `unreadable_or_foreign_dependencies_are_unknown_not_absent` covers a denied reading, a replaced dataset and a reading without the selection; holds then show as unknown. Refusing destructive previews follows in 2.4.                                                             |

## Checks

- After 2.1, `just fmt`, `just check` and `git diff --check`: 219 Rust tests and all 15 OpenSpec items passed. Nix omitted aarch64 Linux.
