# 0003. Prefer structured OpenZFS CLI output

**Status:** Accepted

## Context

The host supplies OpenZFS tools, but installed userspace and the loaded kernel module can differ. The explorer needs reliable pool topology, space and property origins across versions without binding the binary to one library ABI.

## Decision

Start with the fixed, unprivileged `zpool` and `zfs` queries in the [Debian 13 lab](../../tests/vm/README.md#inventory-probes-for-01). Use the two native `zfs version` lines and the verified JSON 0.1 formats for inventory. Check each command independently. A version match alone does not establish support.

Normalize results behind the storage adapter. Match pools by GUID and dataset readings by full name and GUID. Keep [pool listing rules](0012-pool-summary-parser.md) separate from the dataset listing contract: the guest returns valid empty dataset JSON with a diagnostic on stderr. A denied probe is neither an empty result nor evidence of an unsupported command. Do not retry as root.

Use `zpool get -j all` without request-supplied targets. Retain only pool identity, compatibility, read-only state and native feature evidence. Never forward arbitrary properties or raw diagnostics to clients.

## Alternatives

`libzfs` bindings can expose richer data but add ABI and native packaging constraints. Parsing human-readable tables is sensitive to locale, columns and version changes. Consider a narrowly tested machine-readable fallback only if a real target needs one.

## Consequences

Process creation and parsing have a cost. Share samples across clients and retain sanitized fixtures with tool versions to catch output changes. Separate queries can race an external change. If identities disagree, report an incomplete observation rather than attaching properties to a different resource. The guest results do not establish support for other versions, partial JSON support or different device permissions.
