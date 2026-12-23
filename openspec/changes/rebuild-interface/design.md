# Interface design

**Scope approved.** Follow the [interaction design](../../../docs/UX.md) and [ADR 0034](../../../docs/decisions/0034-interface-foundation.md).

## Direction

The [mockup](mockup.html) is the visual reference with invented data; the specs decide behavior. The maintainer reviewed the first slice on it:

- One dense layout with flat surfaces and lines instead of cards. Color marks state and measurements only, so buttons and the selection stay neutral.
- The dashboard starts with problems, then pools, load and the largest datasets. Sizes appear as bars inside the tables.
- Tables sort by column. A context menu in the tree repeats actions that are also visible elsewhere.
- Settings are a page at the foot of the tree, not a menu.
- A dataset has two tabs, Overview and Snapshots. A pool shows its devices as symbols and in one table.

## Layout

| Area    | Content                                                                  |
| ------- | ------------------------------------------------------------------------ |
| Top bar | Host, mode, user                                                         |
| Left    | Resizable tree with size, health and lock state; Settings at its foot    |
| Center  | Path, title with state, at most two visible actions and a menu, tabs     |
| Bottom  | One list of tasks: running first, then finished. The bar itself folds it |

Each tab has its own URL. Unavailable actions stay in the menu with their reason. On narrow screens the tree collapses above the content.

## Dialogs

The action URL returns a page, or only its `main` part when HTMX asks for it. Errors, stale plans and an expired session render in the open dialog. An expired session never swaps a login page into a fragment. Focus moves into the dialog and returns to the button that opened it. Destructive confirmation keeps its typed name.

Sizes accept units such as `128K` or `1.5T`; the review shows exact bytes. A property with a fixed set of values is a list. Several property changes of one dataset are reviewed and applied together, one native command after another. The result names each command that ran, and the first failure stops the rest.

## Task list

`serve` keeps the last 100 results in memory: time, account, operation, target and outcome, never secrets. They use the task stream with the origin `zfsui`. A write still running shows as running, an unanswered one as unknown. A restart clears the list; durable records come with structured journald logs in 0.5. Journal entries load below the tasks only on request. The bar counts running tasks and names the newest two.

## Metric history

`serve` samples for as long as it runs and keeps averages and peaks for the hour, 6 hours, day, week and month in memory ([ADR 0037](../../../docs/decisions/0037-metric-history.md)). The dashboard loads the chosen range once and extends it from the stream. A gap stays a gap.

## Connections and late answers

Browsers open about six connections per host, and every event stream holds one. A hidden tab therefore closes its streams and starts from a fresh snapshot when it is shown again. More than three visible dashboards in one browser still exceed the limit; a shared stream or HTTP/2 can solve that later.

Closing the dialog aborts a pending form or review. Apply cannot be taken back, so its answer opens the dialog again.

The palettes lose the accent role of [ADR 0021](../../../docs/decisions/0021-built-in-palettes.md), because color now stands only for state and measurements.

## Invented NAS

[`nas`](../../../crates/zfsui/examples/nas.rs) is a test program and never part of a release. It runs the real server and the real helper socket over [storage in memory](../../../crates/zfsui/tests/common/nas.rs) that answers native queries and obeys native commands. Browser tests therefore cover sessions, plans and the helper protocol. OpenZFS itself is only tested in the Debian guest.
