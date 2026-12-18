# Add a read-only OpenZFS explorer

**Status: implemented, reviewed and archived.** The [baseline specs](../../../specs/) describe the result; this file keeps the original plan. No version has been released.

## Why

An administrator should be able to inspect existing storage without importing it into a management database, installing a permanent service or granting write access. Prove the path from real Debian output to the browser before planning storage mutations.

## What Changes

- Propose a single Rust executable with a foreground `serve --read-only` mode and an isolated fixture-backed `demo` mode.
- Detect OpenZFS tools, module versions, per-command support and per-pool feature states. Display pool health, capacity, topology and dataset properties through a versioned API and compact web interface.
- Protect host reads with existing Linux identities via PAM. Deny mutations independently of UI controls. Demonstrate the contract with fixtures, a disposable Debian 13 guest and Playwright.

## Capabilities

### New Capabilities

- `host-discovery`: [Probe host support and per-pool feature states](specs/host-discovery/spec.md).
- `zfs-inventory`: [Read pool topology, datasets and property origins](specs/zfs-inventory/spec.md).
- `explorer-access`: [Separate authenticated read-only access from the demo](specs/explorer-access/spec.md).
- `explorer-ui`: [Navigate the same inventory through browser and API](specs/explorer-ui/spec.md).

### Modified Capabilities

None. No implemented baseline exists yet.

## Impact

Future work introduces the first application, OS probes, authentication boundary and integration tests. No installer, account creation, unit changes, pool upgrades, task controls, sharing writes, OIDC, Git history or remote administration in this change. See [design](design.md) and [implementation tasks](tasks.md). Do not archive until the scenarios are demonstrated.
