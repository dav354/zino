## 1. Review

- [x] 1.1 Review the [scope](proposal.md), [design](design.md) and [browser scenarios](specs/explorer-ui/spec.md) before implementation.

## 2. Layout

- [x] 2.1 Separate the panel header and scrollable body in the shared layout. Preserve the server-rendered snapshot, stream status and full History link. Check the fallback in Rust and Playwright without scripts.
- [x] 2.2 Add collapse, pointer and keyboard resizing, viewport bounds and tab-local restoration. Test navigation, reload, two tabs, blocked storage, invalid values and keyboard focus in demo Playwright tests (`tests/e2e/demo.spec.js`, removed in 8cacb84).
- [x] 2.3 Update the Rust and browser assertions that forbid every button. Allow only the intended presentation controls in the panel and keep the checks against login or mutation controls in the demo.

## 3. Inline history

- [x] 3.1 Add Tasks and History controls. Fetch the existing history API only on demand. Render the snapshot as text, handle empty, denied, failed and signed-out responses and ignore outdated requests.
- [x] 3.2 Use Playwright with the demo and intercepted responses to check ordering, escaping, request counts, delayed responses, fallback and error recovery. Verify task updates continue without duplicate subscriptions.
- [x] 3.3 Extend [guest Playwright coverage](../../../../tests/e2e/explorer.spec.js) for denied and readable journal access, a scrub state change out of view and unchanged visible/hidden page keepalives. Run the existing Debian guest suite, including restart and read-only checks.

## 4. Evidence and review

- [x] 4.1 Run the project checks and local demo suite. Record results for each scenario and applicable [vision promises](../../../../VISION.md#promises-worth-testing) in `evidence.md`, distinguishing simulated responses from guest tests.
- [x] 4.2 Update the README preview and UX guide for the verified behavior and request review.
- [x] 4.3 After approval and merge, archive the change, reconcile `explorer-ui` and update links.
