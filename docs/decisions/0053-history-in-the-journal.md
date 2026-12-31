# 0053. Keep the history in the system journal

**Status:** Accepted; used by [Record a complete history](../../openspec/changes/record-history/proposal.md)

## Context

The history shows events of ZED and messages of the scrub and TRIM units. It cannot say since when a mount is missing or a disk has SMART findings, because Zino only looks while someone has a page open. The log of the helper names the operation but not the person. A store of its own would be a second truth and would leave with Zino.

## Decision

- `serve` looks at everything that needs attention every five minutes, with the readings and the function of the dashboard. It asks a sleeping disk nothing.
- It writes one entry when a problem begins, when its severity changes and when it ends. After a start it reads its open entries back, so that a restart neither repeats nor forgets one. What could not be read neither begins nor ends a problem.
- The helper adds the person, the object and the result to the entry of each change. Readings are not part of the history.
- Entries go to journald through its native socket as structured fields with a fixed message ID for each kind, plus a readable text.
- The history accepts an entry only if journald itself, in the fields that a sender cannot set, attributes it to the user and the unit that write such entries.
- Run by hand, Zino writes no entries, because journald could not tell it from another program of that account.

## Alternatives

- **A database below `/var/lib/zino`** is independent of the size of the journal, but needs a schema, a cleanup and a backup.
- **Only ZED** knows nothing about mounts, SMART values, schedules and shares.
- **Lines on standard error**, as today, need a parser for our own text.
- **`tracing` with `tracing-journald`** writes the same fields and brings several crates for a few kinds of entries. Reconsider it if logs need levels and spans.

## Consequences

The history begins with the first entry and ends where journald cleaned up; a host that keeps its journal only in memory loses it at a restart, which the page says. A problem that begins and ends between two looks is missed. The name of the person comes from `serve`, so one that was taken over can write a wrong one ([ADR 0049](0049-service-account-and-grants.md)).
