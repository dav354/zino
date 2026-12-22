# Read-only explorer design

## Context

The first implementation targets an existing Debian 13 NAS and must remain testable without one. See the [proposal](proposal.md) for scope and exclusions.

## Goals / Non-Goals

Deliver a vertical slice: a guest reports a pool, the adapter parses it, an authenticated API returns it and the dashboard renders it. Then expand to partial failures, topology and dataset properties.

## Process boundary for 0.0.1

Apply [ADR 0004](../../../../docs/decisions/0004-privilege-separation.md) to the [two verified pool queries](../../../../tests/vm/README.md#observations-for-001). Use direct unprivileged reads only. Report denied access without invoking a helper or retrying as root. [ADR 0013](../../../../docs/decisions/0013-foreground-login.md) defines the foreground login policy.

## Decisions to review

1. **Select a backend at startup.** The [two routers](../../../../ARCHITECTURE.md#one-executable-distinct-trust-boundaries) enforce the [access and isolation contract](specs/explorer-access/spec.md). Keep startup options typed and defer file configuration to [setup](../../../../ROADMAP.md#05--installation-maintenance-and-first-external-testers).
2. **Scope observations.** Group pool features by GUID and dataset properties by full dataset identity. Expose only selected typed fields, not raw command output or arbitrary user properties.
3. **Test foreground access first.** Try the invoking OS account, not a username from the environment. Verify PAM service selection, account checks and session limits in Debian. Require separate review and tests before adding any privileged read operation.
4. **Share the read model.** Map capabilities, pools and datasets to `/api/v1/` resources and server-rendered views. Keep observation time and structured failures attached to each result. `serve` keeps the last successful reading of each section in memory and attaches it as stale when a refresh of that section fails. The demo retains nothing. Pages match retained and fresh sections by GUID before combining them.

## Risks / Trade-offs

- A failed optional query must not discard successful observations. Test [partial CLI support](specs/host-discovery/spec.md#scenario-partial-cli-support) separately from a [required listing failure](specs/zfs-inventory/spec.md#scenario-discovery-error).
- A PAM stack may not support unprivileged verification. Reproduce those limits in the guest and block unsupported profiles.
- A concurrent SSH edit may invalidate the [current selection](specs/explorer-ui/spec.md#scenario-selection-disappears) between reads.

## Validation and rollback

Use sanitized fixtures, fake command runners recording every invocation, an isolated guest with disposable disks and browser tests. Compare before/after storage properties, account and service configuration; distinguish expected OS authentication logs from configuration writes. Only the test harness may prepare or modify guest storage. Stop the foreground process to remove the explorer; no system restore should be necessary.
