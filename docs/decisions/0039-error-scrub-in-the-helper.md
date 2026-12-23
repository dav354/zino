# 0039. Let the helper scrub known errors

**Status:** Accepted

Extends the operations of [ADR 0022](0022-foreground-helper.md). Who may use the helper stays the same.

## Context

`zpool scrub -e` reads only the blocks in the pool's error log. The probes on OpenZFS 2.4.4 showed that it succeeds without doing anything on a clean pool, that `zpool status -j` describes neither its progress nor its pause, and that a paused error scrub makes a normal scrub fail.

## Decision

The helper accepts `scrub.errors`, with or without `--datasets`, and runs `zpool scrub -e` only if its own reading lists data errors and no scan is active. zfsui does not pause or stop an error scrub, since it could not show the state it changes.

## Alternatives

- Parsing the text of `zpool status` would add a second, unstable format for one line of progress.
- Offering it always would report success for a command that did nothing.

## Consequences

A plain `zfsui helper` allows one more read-only pass over a pool. An operator who paused an error scrub in a terminal has to resume it there before a normal scrub can start.
