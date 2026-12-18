# 0004. Keep HTTP outside the privileged process

**Status:** Proposed

## Context

The browser, API and future extensions process untrusted input. Some host operations may require rights that no HTTP handler should hold. Read-only must still apply to a hand-crafted request.

## Decision

Run the web service unprivileged. Where native permissions cannot suffice, use a separate helper mode of the same executable over a restricted Unix socket. Validate peer identity, typed operation, target, scope, read-only policy and preconditions independently. Do not offer arbitrary argv, shell, file access or service control. Establish the minimum required reads in the VM before approving a helper contract.

## Alternatives

Running HTTP as root makes every web bug a host risk. A broad sudo rule exposes a general command channel. Direct unprivileged reads are preferable whenever sufficient.

## Consequences

Design and test a small versioned local protocol. Deny unknown operations, unexpected peers, out-of-scope targets and stale approvals. A write-capable helper must not be reachable in explorer or demo mode. A separate process limits privileges but does not replace authorization.
