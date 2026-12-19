# Verify smoke checks on GitHub and isolate guest runs

**Status: blocked on an approved GitHub remote and a suitable KVM runner.**

## Why

The [smoke workflow](../../../.github/workflows/check.yml) exists but has no GitHub run evidence. The Debian guest must never execute untrusted changes on a privileged runner.

## What Changes

- Verify the existing unprivileged smoke job first. Add a separate trusted guest smoke job only after runner isolation and revision selection have been reviewed.
- Exclude release jobs, publishing, persistent lab access and changes to the platform support matrix.

## Capabilities

### New Capabilities

- `ci-checks`: [Fast checks and trusted guest execution](specs/ci-checks/spec.md).

### Modified Capabilities

None.

## Impact

GitHub Actions and lab documentation only. No permission to create a remote, push commits, provision runners or enable Actions. See [design](design.md) and [tasks](tasks.md).
