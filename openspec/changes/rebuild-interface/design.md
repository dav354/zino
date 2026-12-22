# Interface design

**Scope approved.** Follow the [interaction design](../../../docs/UX.md) and [ADR 0034](../../../docs/decisions/0034-interface-foundation.md).

## Start with one vertical slice

Build the dataset page completely before converting the rest: tree, tabs, toolbar, one dialog from form to review to result, and the task row it creates. Review screenshots of the slice in the demo with the maintainer. Convert the dashboard and pool page only after that.

## Layout

| Area    | Content                                                                        |
| ------- | ------------------------------------------------------------------------------ |
| Top bar | Host, mode, user, appearance                                                   |
| Left    | Resizable tree with health and lock state                                      |
| Center  | Breadcrumb, toolbar, tabs. Dataset: Summary, Properties, Snapshots, Encryption |
| Bottom  | Tasks and History, as today                                                    |

Each tab has its own URL. Unavailable actions stay visible with their reason. On narrow screens the tree collapses above the content.

## Dialogs

The action URL returns a page, or only its `main` part when HTMX asks for it. Errors, stale plans and an expired session render in the open dialog. An expired session never swaps a login page into a fragment. Focus moves into the dialog and returns to the button that opened it. Destructive confirmation keeps its typed name.

## Own operations in the task panel

`serve` keeps the last 100 results in memory: time, account, operation, target and outcome, never secrets. They use the task stream with the origin `zfsui`. A write still running shows as running, an unanswered one as unknown. A restart clears the list; durable records come with structured journald logs in 0.5.

## Demo

The demo needs enough data to judge the layout: about 40 datasets on several levels, snapshots, a locked encryption root and a degraded pool. It also needs simulated actions, so that dialogs can be reviewed without a host. Label them as simulated and keep them away from host adapters.

## Open questions

Settle these when reviewing the vertical slice.

- Which default accent and dark appearance fit best? Decide on screenshots of the slice.
- Should Standard and Advanced stay per tab until per-user settings exist in 0.5?
