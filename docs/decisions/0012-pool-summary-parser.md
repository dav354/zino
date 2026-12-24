# 0012. Decode pool summaries from verified OpenZFS JSON

**Status:** Accepted

## Context

The [Debian 13 capture](../../tests/vm/README.md#pool-queries) shows that the two pool queries disagree on how to represent an empty inventory. A blank listing alone cannot distinguish that result from lost output. The other queries follow [ADR 0003](0003-zfs-cli-over-libzfs.md).

## Decision

Use `serde` with `derive` for typed input records and `serde_json` for decoding. Keep the native field layout out of the read model.

- Decode the captured `zpool list` output contract (version 0.1). Check the command and version, pool identity, health and exact unsigned decimal byte counts. Never substitute zero for missing or invalid values. Preserve unfamiliar health strings.
- For a successful, complete listing with zero stdout bytes and no diagnostic, require a successful, valid `zpool status` response with an empty `pools` object before reporting an empty inventory. If the readings disagree, report an observation error rather than inventing a pool or a capacity.
- Treat a failed command, timeout, truncation, whitespace-only output or invalid JSON as an error. Never include raw output in the error. A valid populated listing does not require the optional status query to succeed.

## Alternatives

Accepting blank output directly is cheaper but can hide a broken capture. Rejecting every blank listing hides a verified empty host. A dynamic JSON tree needs manual type checks throughout the adapter. A custom JSON decoder adds maintenance and malformed-input risks.

## Consequences

The empty case requires a second observation and can race an external pool change. This does not establish support for other output versions.
