# Read-only explorer design

## Context

The development shells exist, but no Rust workspace, web service or test guest does. The first implementation must work on an already configured Debian 13 NAS and remain testable without one. A fixture demo must not conceal a failed live probe.

## Goals / Non-Goals

Deliver a vertical slice: a guest reports a pool, the adapter parses it, an authenticated API returns it and the dashboard renders it. Then expand to partial failures, topology and dataset properties. Do not design write APIs, enable pool features, provision users, install units or require optional services.

## Decisions to review

1. **Select the data source at startup.** Use a read-only interface with separate live and fixture implementations. The demo can run without PAM, host tools or a helper. Do not allow switching to live data via a request parameter.
2. **Use native observations.** Start with `zfs version` and separate machine-readable probes for pool status, list and properties and dataset list and properties. Capture versions and sanitized fixtures in the guest. Keep raw version suffixes. Group pool features by GUID and dataset properties by full dataset identity. Never send raw command output or arbitrary user properties to the browser.
3. **Authenticate locally.** Propose loopback-only foreground service with an existing user verified through PAM, including account checks. Test the invoking account first. Agree on identity matching, PAM service selection and session limits before serving host data. A non-login daemon identity is not a human login. Do not require installing a group, PAM policy file or daemon for a manual run.
4. **Minimize privilege.** Use unprivileged queries wherever possible. If a probe requires additional rights, show it as unavailable until a typed, strictly read-only helper operation has separate approval and tests. No arbitrary commands, generic file access or writable adapter in this release.
5. **Share the read model.** Candidate resources under `/api/v1/` are capabilities, pools and datasets. Return stable identities, observed time, typed space values, value provenance and structured failures. Render server-side views with embedded assets. Validate the same settings schema for manual and future setup flows.

## Risks / Trade-offs

- A working JSON probe for one command cannot predict others. Keep supported results when one optional query fails. Distinguish stale evidence from a current empty list.
- Userland and kernel can be upgraded independently. Display a discrepancy; do not conclude that a feature is safe, missing or active solely from versions.
- An unprivileged PAM flow may not support all local policies. Never request shadow access, allow anonymous fallback or log passwords. Reproduce limits in the guest and block unsupported profiles.
- Concurrent SSH changes can invalidate a selected node. Preserve the target's identity, mark disappearance and refresh rather than silently selecting a replacement.

## Validation and rollback

Use sanitized fixtures, fake command runners recording every invocation, an isolated guest with disposable disks and browser tests. Compare before/after storage properties, account and service configuration; distinguish expected OS authentication logs from configuration writes. Only the test harness may prepare or modify guest storage. Stop the foreground process to remove the explorer; no system restore should be necessary.
