## 1. Review

- [x] 1.1 Review the findings, ADRs 0027 to 0030 and the amendments to ADRs 0025 and 0026 with the maintainer.

## 2. Foundations

- [x] 2.1 Add `just cov` and `just mutants` with matching LLVM tools and `cargo-mutants` in the dev shell.
- [x] 2.2 Replace hand-written C declarations with `libc` (ADR 0027).

## 3. Helper

- [x] 3.1 Type responses with one payload and name the grant once per request (ADR 0028).
- [x] 3.2 Hold grants in one set and answer scope with all of them (ADR 0029).
- [x] 3.3 Move each dataset operation into one module behind a trait and check grant, subtree and pool in one dispatcher. Check pool writability before snapshots too.
- [x] 3.4 Let native writes run to completion, one at a time, answer reads concurrently and report timed-out comparisons (ADR 0030).
- [x] 3.5 Overwrite passphrases and request buffers before release.
- [x] 3.6 Restore only into directories the requesting account could write (ADR 0025).
- [x] 3.7 Refuse key changes for roots that use a key file (ADR 0026).
- [x] 3.8 Keep a native write running and locked when the helper stops or restarts ([ADR 0035](../../../../docs/decisions/0035-writes-survive-helper-restart.md)).

## 4. serve

- [x] 4.1 Move review, helper access and apply into a plan service with typed results. Keep it independent of datasets so that shares and schedules can use it, and move the text helpers `preview` and `cli` take from the HTML views.
- [x] 4.2 Add a write-session extractor, checkbox fields, one denial helper and `Outcome` constructors.
- [x] 4.3 Keep user-facing text in one message table and render a stable `data-reason` marker.
- [x] 4.4 Use `current-password` for the load-key passphrase field and a minimum length for new passphrases. An existing passphrase can have fewer than eight characters because OpenZFS counts bytes.
- [x] 4.5 Check one sign-in at a time; another waits at most ten seconds.
- [x] 4.6 Quote apostrophes in displayed commands and name every granted operation on dataset pages.

## 5. Tests

- [x] 5.1 Test restore path handling locally with an injectable mount check.
- [x] 5.2 Add property tests for validators and native output parsers.
- [x] 5.3 Assert on reason markers, split long scenario tests and build the fake root with a builder.
- [x] 5.4 Run mutation testing on `change/` and `helper/`, cover surviving mutants that hide a missing check and record the rest.
- [x] 5.5 Test write completion, busy refusal, concurrent reads and timed-out comparisons.

## 6. Acceptance

- [x] 6.1 Run the Debian guest end-to-end, including restore permission across accounts, a busy refusal and a helper stopped and restarted during a write, and record the evidence.
- [x] 6.2 Map every scenario to evidence, update operator documentation and request review.
- [x] 6.3 After merge, archive the change, reconcile baseline specs and update links.
