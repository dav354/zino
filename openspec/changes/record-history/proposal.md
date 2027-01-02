# Record a complete history

**Status: approved on 2026-12-30.** It follows [Configure Zino with files](../configure-with-files/proposal.md) and builds on [ADR 0053](../../../docs/decisions/0053-history-in-the-journal.md).

## Why

The list of what needs attention says what is wrong now, not since when. The history knows pools and scrubs, but not a missing mount, a failing disk or who changed a share.

## What Changes

- **A look every five minutes**, also with no page open.
- **Begin and end** of everything that needs attention, as entries in the system journal, also while its warning is muted.
- **Every change through Zino** with person, object and result.
- **One history** for all of it, in the task panel and on its page, with a filter for problems, changes and native work.

Not in this change: notifications, a search in the text and entries of a run by hand.

## Capabilities

### New Capabilities

- `change-history`: [What is recorded and what is shown](specs/change-history/spec.md).

### Modified Capabilities

- `write-helper`: [The entry of a change](specs/write-helper/spec.md).

## Impact

A background task in `serve`, structured entries from both processes and one more journal query. No new dependency. See the [design](design.md) and the [tasks](tasks.md).
