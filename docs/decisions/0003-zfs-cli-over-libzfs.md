# 0003. Prefer structured OpenZFS CLI output

**Status:** Proposed

## Context

The host supplies OpenZFS tools, but installed userspace and the loaded kernel module can differ. The explorer needs reliable pool topology, space and property origins across versions without binding the binary to one library ABI.

## Decision

Start with fixed `zpool` and `zfs` queries using JSON where supported. Normalize results behind a storage adapter. Validate the [capability probes](../../ARCHITECTURE.md#zfs-capabilities-host-support-is-not-pool-state) against Debian 13 guest fixtures before accepting this decision.

## Alternatives

`libzfs` bindings can expose richer data but add ABI and native packaging constraints. Parsing human-readable tables is sensitive to locale, columns and version changes. Consider a narrowly tested machine-readable fallback only if a real target needs one.

## Consequences

Process creation and parsing have a cost. Share samples across clients and retain sanitized fixtures with tool versions to catch output changes.
