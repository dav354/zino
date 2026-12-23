# Several snapshots evidence

- **Shared blocks:** `tests/vm/capture.py e2e-lifecycle` compares the estimates for each of two snapshots and for both in a Debian 13 guest, destroys both through the browser and checks root's listing. Browser test `selected snapshots are reviewed together in the dialog` covers the same with scripts.
- **Selected snapshot is gone:** `several_snapshots_are_destroyed_after_one_review` (fixture). At Apply the plan is derived again, as for every destruction.
- **Held or cloned snapshot:** the check is the one for a single snapshot, covered by the lifecycle guest for holds and clones and by the fixture tests of destruction.
- The probe on OpenZFS 2.4.4 showed that a missing name is skipped with exit 0 and that the dry run does not report a hold.
