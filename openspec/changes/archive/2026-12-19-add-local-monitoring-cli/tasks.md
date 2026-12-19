## 1. Review and command dispatch

- [x] 1.1 Review the output, journal snapshot limits and exit codes in [design](design.md).
- [x] 1.2 Separate command parsing from web startup. Test all valid forms, invalid combinations, root refusal and unchanged listener options without touching host storage.

## 2. Local reads

- [x] 2.1 Build `status` and `tasks` with the existing readers. Use fixtures for degraded, empty, denied and malformed data, history, unknown values and terminal control characters. Assert stdout, stderr, exit codes and permitted query lists.
- [x] 2.2 Implement `tasks follow`. Use a fake runner and clock for changes, journal read counts, interruption, stale readings, disappearance and recovery.

## 3. Acceptance

- [x] 3.1 In the [Debian guest](../../../../tests/vm/README.md#the-explorer-end-to-end), run commands as the test account with no web server. Compare with native readings and the explorer for the same paused scrub. Interrupt follow and verify native continuity and no writes.
- [x] 3.2 Run project checks, map both deltas to results in [evidence.md](evidence.md), update the CLI guide and README and request review.
- [x] 3.3 After merge, archive and reconcile both baseline specs and links.
