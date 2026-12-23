## 1. Review

- [x] 1.1 Review the scope, presets, confirmation and open questions with the maintainer, together with [ADR 0025](../../../../docs/decisions/0025-file-access-in-snapshots.md) and [ADR 0026](../../../../docs/decisions/0026-encryption-key-input.md).
- [x] 1.2 Probe the native contract in the disposable Debian guest as listed in the [design](design.md#native-contract). Record the results and reconcile the design. Production changes need approval after the probe.

## 2. Implementation and acceptance

- [x] 2.1 Read origins, clones, holds and encryption state into the inventory and show them without a helper.
- [x] 2.2 Add typed confirmation to plans in `serve`.
- [x] 2.3 Create filesystems and volumes with presets; reset overrides recursively.
- [x] 2.4 Destroy datasets and snapshots, clone and roll back.
- [x] 2.5 Compare snapshots and restore a file through the helper.
- [x] 2.6 Create encrypted filesystems; load, unload and change keys.
- [x] 2.7 Build each preview in the shared preview module. New `zino plan` forms were dropped; see the [roadmap](../../../../ROADMAP.md#03--controlled-zfs-writes).
- [x] 2.8 Exercise every operation in the Debian guest, and every refusal and failure that depends on OpenZFS or the kernel; refused input stays with the fixtures. Run the main path with scripts too. Restore a test file and verify its contents. Check pool history, the journal, logs and reports for the test passphrase.
- [x] 2.9 Map every scenario to evidence, review ADRs 0025 and 0026, update operator documentation and request review.
- [x] 2.10 After merge, archive the change, reconcile baseline specs and update links.
