## 1. Lab and review

- [x] 1.1 Add a guest probe: what sudo passes, socket ownership and `SO_PEERCRED` for `alice`, another account and root, and which scrub and TRIM commands need root. Record the results in the [lab notes](../../../../tests/vm/README.md).
- [x] 1.2 Review the lab, the protocol and [ADR 0022](../../../../docs/decisions/0022-foreground-helper.md) with the maintainer before writing the helper.

## 2. Helper

- [x] 2.1 Add `zfsui helper [--read-only]`: startup checks, socket lifecycle, peer check and the versioned protocol. Test refusals with a fake runner and real socket pairs.
- [x] 2.2 Validate pool name, GUID and expected state from a fresh root reading and map each operation to a fixed argument vector. Test every operation, every refusal and option injection.

## 3. Plans and interface

- [x] 3.1 Add preview and apply routes with single-use, session-bound, two-minute plans and stale checks. Test read-only, missing helper, double submit, expiry, cross-origin and anonymous requests.
- [x] 3.2 Render controls on pool pages and task rows only where state allows them, as plain forms. Test the demo, no-script use and escaping with Rust and Playwright.

## 4. Acceptance

- [x] 4.1 Extend the [guest harness](../../../../tests/vm/README.md#the-explorer-end-to-end): run `sudo zfsui helper` for `alice`, then start, pause, resume and stop a scrub and a TRIM from the browser, change state over SSH between preview and apply, connect as another account, restart the helper and start it with `--read-only`. Compare every step with root readings and confirm no other storage change.
- [x] 4.2 Run project checks, record [evidence](evidence.md) and [promises](../../../../VISION.md#promises-worth-testing), update README and CLI guide and request review. Accept ADR 0022 only if the guest confirms it.
- [x] 4.3 After merge, archive and reconcile the specs.
