# 0012. Decode pool summaries from verified OpenZFS JSON

**Status:** Accepted

## Context

The [Debian 13 capture](../../tests/vm/README.md#observations-for-001) shows that the two pool queries disagree on how to represent an empty inventory. A blank listing alone cannot distinguish that result from lost output. The [broader CLI proposal](0003-zfs-cli-over-libzfs.md) still lacks evidence for the other commands. This decision covers only the fixture-backed pool summary parser for 0.0.1, not process execution, permissions or authentication.

## Decision

Use `serde` 1 with `derive` for typed input records and `serde_json` 1 for JSON decoding in `crates/zfsui`. These are the first production dependencies. Keep the native field layout out of the read model.

- Decode the captured `zpool list` output contract (version 0.1). Check the command and version, pool identity, health and exact unsigned decimal byte counts. Never substitute zero for missing or invalid values. Preserve unfamiliar health strings.
- For a successful, complete listing with zero stdout bytes and no diagnostic, require a successful, valid `zpool status` response with an empty `pools` object before reporting an empty inventory. If the readings disagree, report an observation error rather than inventing a pool or a capacity.
- Treat a failed command, timeout, truncation, whitespace-only output or invalid JSON as an error. Never include raw output in the error. A valid populated listing does not require the optional status query to succeed.

## Alternatives

Accepting blank output directly is cheaper but can hide a broken capture. Rejecting every blank listing hides a verified empty host. A dynamic JSON tree needs manual type checks throughout the adapter. A custom JSON decoder adds maintenance and malformed-input risks. `libzfs` is outside this narrow experiment.

## Consequences

The two crates and their transitive dependencies enter the Cargo lockfile after approval. The empty case requires a second observation and can race an external pool change. Test the captured cases, contradictory readings, malformed records, numeric overflow and failed probes before using the parser with a live adapter. This does not establish support for other output versions or accept ADR 0003 in full.
