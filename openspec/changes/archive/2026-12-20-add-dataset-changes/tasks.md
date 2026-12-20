## 1. Review

- [x] 1.1 Review the snapshot scope, five properties and explicit subtree grant with the maintainer. Draft the [design](design.md) and [ADR 0023](../../../../docs/decisions/0023-dataset-write-scope.md).
- [x] 1.2 Review the design and scenario deltas for the lab. Production changes still require approval after the probe.
- [x] 1.3 Probe native reads, writes, refusals and literal sudo argument matching in the disposable Debian guest. Record the [results](../../../../tests/vm/README.md#dataset-writes-for-03) and reconcile the design with the observed sources and limits.

## 2. Implementation and acceptance

- [x] 2.1 List native snapshots on filesystem and volume pages without helper access. Test empty, failed and refreshed readings.
- [x] 2.2 Resolve the explicit startup grant and add typed scope discovery. Check option conflicts, default maintenance-only behavior, peer authorization and changed identities.
- [x] 2.3 Implement and test snapshot plans, collision and subtree checks, bounded requests, one native invocation and readback.
- [x] 2.4 Implement and test property plans, source and capability checks, space constraints, fixed set/inherit operations and readback.
- [x] 2.5 Wire the dataset forms, preview, single-use session plans and outcomes into the explorer. Test authorization, stale plans, concurrent submissions and failure reporting.
- [x] 2.6 Exercise the helper socket and browser in Debian with and without scripts. Compare native state and history, including scope changes, refusals and unrelated storage.
- [x] 2.7 Map every scenario to evidence, review ADR 0023 against the guest results, update operator documentation and request review.
- [x] 2.8 After merge, archive the change, reconcile baseline specs and update links.
