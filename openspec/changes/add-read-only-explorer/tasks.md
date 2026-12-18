## 1. Review and test boundary

- [ ] 1.1 Review the proposed CLI, PAM service and identity policy, session expiration, supported Debian baseline, output formats and minimum permissions.
- [ ] 1.2 Verify the existing Nix shells on target developer systems and define a minimal Rust workspace with a plain Cargo build path.
- [ ] 1.3 Prepare a disposable Debian 13 QEMU image with matching ZFS tools and module, fresh overlays and virtual disks. Reject host device passthrough.
- [ ] 1.4 Add GitHub Actions checks for formatting, lint, fixture tests and an isolated guest smoke test without exposing privileged runners to untrusted code.

## 2. Native observations

- [ ] 2.1 Capture sanitized, versioned guest fixtures for empty, healthy, degraded, nested, locked, denied, unsupported and malformed cases.
- [ ] 2.2 Implement bounded, fixed read probes and a recording fake. Check both versions, per-command output support and different flags on two pools.
- [ ] 2.3 Parse pool identity, health, capacity, VDEV hierarchy, dataset types, units, mount state and property origins. Cover partial failures and refresh after external changes.

## 3. Access and delivery

- [ ] 3.1 Implement validated configuration and separate foreground and fixture entry points. Prove manual startup creates no account, service, credential or configuration file.
- [ ] 3.2 Test PAM authentication, account denial, policy, logout, session expiry and unavailable PAM in the guest. Confirm secrets are absent from diagnostics.
- [ ] 3.3 Expose the scoped read API. Test unauthenticated reads and direct mutation attempts at every boundary, including any separately approved helper.
- [ ] 3.4 Embed the dashboard, tree, details, origin labels, capability explanations, refresh behavior and persistent demo marker. Verify no host calls from demo.

## 4. Acceptance

- [ ] 4.1 Exercise healthy, degraded, empty, stale and partial inventory in Playwright. Compare rendered values and API output with guest observations.
- [ ] 4.2 Modify a guest dataset through the harness, refresh, remove the selection and verify no stale target substitution. Compare pre/post guest state and stop the explorer.
- [ ] 4.3 Document supported versions, missing capabilities, authentication limits and verified run commands. Record scenario evidence, request review and archive only after merge.
