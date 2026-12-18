## 0.0.1 checkpoint inside 0.1

Start with the lab. These are slices of the tasks below, not a separate release or approval for the entire explorer.

- [x] A. Boot a disposable Debian 13 guest (1.3). Record tool and loaded module versions, effective permissions and sanitized fixtures before and after the harness creates one healthy pool (2.1). Report denied or unsupported queries rather than escalating. See [observations and fixtures](../../../../tests/vm/README.md#observations-for-001).
- [x] B1. Build the [minimal Cargo workspace](../../../../Cargo.toml) and check the [smoke workflow](../../../../.github/workflows/check.yml) locally (1.2, 1.4). Hosted execution and guest CI remain unverified.
- [x] B2. Review [the pool parser and its dependencies](../../../../docs/decisions/0012-pool-summary-parser.md).
- [x] B3. Review [foreground login](../../../../docs/decisions/0013-foreground-login.md) based on the [guest PAM results](../../../../tests/vm/README.md#pam-as-an-unprivileged-caller) before live access (1.1).
- [x] B4. Implement the [PAM binding](../../../../docs/decisions/0014-pam-binding.md) and [verify it in the guest](../../../../tests/vm/README.md#the-in-tree-binding) for authentication and account denial (part of 3.2). Logout, expiry and an unavailable stack follow with the web layer.
- [x] C1. Decode captured pool summaries (2.3). [Rust fixture tests](../../../../crates/zfsui/tests/pools.rs) cover empty, failed, malformed, contradictory and healthy observations without host access.
- [x] C2. Connect the parser to a [bounded read adapter](../../../../crates/zfsui/src/host.rs) for the two verified queries (part of 2.2) and serve it through [`zfsui serve`](../../../../crates/zfsui/src/web.rs): loopback-only login, sessions, `GET /api/v1/pools` and a dashboard (parts of 3.1–3.4). [Fixture tests](../../../../crates/zfsui/tests/web.rs) cover missing, expired and ended sessions, denied and unavailable PAM, write attempts, option-like targets, foreign hosts and origins, and HTML escaping.
- [x] D. Verify the [healthy pool scenario](specs/explorer-ui/spec.md#scenario-healthy-pool-summary) with Playwright against an independent root reading in the guest, with denied access, rejected writes, unchanged storage and no new files or logged passwords as evidence. See [the end-to-end run](../../../../tests/vm/README.md#the-explorer-end-to-end) (parts of 4.1–4.3). GitHub Actions has not run yet.

Keep the full discovery matrix, degraded topology, dataset navigation and property origins, demo and broader refresh cases for the rest of 0.1.

## 1. Review and test boundary

- [x] 1.1 Review the proposed CLI, PAM service and identity policy, session expiration, supported Debian baseline, output formats and minimum permissions. Approved by the maintainer as recorded in ADRs [0003](../../../../docs/decisions/0003-zfs-cli-over-libzfs.md), [0013](../../../../docs/decisions/0013-foreground-login.md), [0014](../../../../docs/decisions/0014-pam-binding.md), [0015](../../../../docs/decisions/0015-web-stack.md) and the [README limits](../../../../README.md#tested-environment-and-limits).
- [ ] 1.2 Verify the existing Nix shells on target developer systems and define a minimal Rust workspace with a plain Cargo build path. Workspace and Cargo path are done (B1); only x86_64 NixOS was verified. The rest moved to [0.2](../../../../ROADMAP.md#02--watch-work-happen).
- [x] 1.3 Prepare a disposable Debian 13 QEMU image with matching ZFS tools and module, fresh overlays and virtual disks. Reject host device passthrough.
- [ ] 1.4 Add GitHub Actions checks for formatting, lint, fixture tests and an isolated guest smoke test without exposing privileged runners to untrusted code. The workflow exists but never ran because there is no remote; moved to [0.2](../../../../ROADMAP.md#02--watch-work-happen).

## 2. Native observations

- [x] 2.1a Capture [versioned Debian guest fixtures](../../../../tests/vm/README.md#inventory-probes-for-01) for empty, healthy, degraded, nested, locked and denied cases. Check two pools with different feature states and compare GUIDs across queries.
- [x] 2.1b Check [synthetic unsupported and malformed responses](../../../../tests/vm/README.md#synthetic-failures) separately from captured guest output. Application handling of partial results remains in 2.2–2.3.
- [x] 2.2 Implement [bounded, fixed probes](../../../../crates/zfsui/src/host.rs) and [discovery](../../../../crates/zfsui/src/discovery.rs). [Recording tests](../../../../crates/zfsui/tests/discovery.rs) check both versions, independent failures, GUIDs and different flags on two pools. The preview still requests only pool summaries.
- [x] 2.3 Parse pool identity, health, capacity, [VDEV hierarchy](../../../../crates/zfsui/src/discovery.rs), [dataset types, units, mount state and property origins](../../../../crates/zfsui/src/dataset.rs). [Fixture tests](../../../../crates/zfsui/tests/discovery.rs) cover the degraded mirror, partial failures, changed sources and removal between reads. Guest and browser refresh checks remain in 4.2.

## 3. Access and delivery

- [x] 3.1 Validate [typed startup options](specs/explorer-access/spec.md#requirement-startup-options) and separate `serve` from `demo`. Check [local demo isolation](../../../../tests/vm/README.md#local-demo-without-a-guest). The [Debian run](../../../../tests/vm/README.md#the-explorer-end-to-end) found no changes to `/etc`, `/home/alice`, `/usr/local` or storage.
- [x] 3.2 Test [PAM authentication and policy](../../../../tests/vm/README.md#the-in-tree-binding), [account denial, logout, session expiry and unavailable PAM](../../../../tests/vm/README.md#http-access-with-real-pam) in the guest. Check diagnostics for test passwords.
- [x] 3.3 Expose [`GET /api/v1/inventory`](specs/explorer-ui/spec.md#scenario-partial-inventory) next to `/pools` in both modes, without client-supplied targets. [Router tests](../../../../crates/zfsui/tests/web.rs) and the [guest run](../../../../tests/vm/README.md#the-explorer-end-to-end) cover unauthenticated reads, partial failures and direct write attempts. No helper exists, so there is no helper boundary to test.
- [x] 3.4 Serve the [dashboard, tree, pool and dataset pages](../../../../crates/zfsui/src/view.rs) without JavaScript. Include origin labels, capability explanations and a marker for stale readings retained in memory, and show a notice instead of a substitute for vanished targets. Mark demo data on every view. The demo router has no host reader. [Router tests](../../../../crates/zfsui/tests/web.rs), the [local demo](../../../../tests/vm/README.md#local-demo-without-a-guest) and the [guest run](../../../../tests/vm/README.md#the-explorer-end-to-end) cover these cases. The guest run did not yet exercise a stale reading or a removed target (4.1–4.2).

## 4. Acceptance

- [x] 4.1 Run the [guest steps](../../../../tests/vm/README.md#the-explorer-end-to-end) in Playwright for healthy, degraded, empty and stale inventory. Compare the page and API with root readings. Partial inventory is covered only by [router tests](../../../../crates/zfsui/tests/web.rs) because the guest cannot fail a single query without replacing system tools.
- [x] 4.2 Change and destroy a guest dataset through the harness, refresh and verify that no other target is substituted. Compare guest state between harness steps and stop the explorer with SIGTERM.
- [x] 4.3a Document [tested versions, missing capabilities, authentication limits and run commands](../../../../README.md#tested-environment-and-limits). Record [scenario evidence](evidence.md).
- [x] 4.3b Open the local synthetic demo in the maintainer's browser and request review. Approved.
- [x] 4.3c Archive the change and reconcile the baseline specs only after merge.
