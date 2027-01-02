# Design

## Properties keep their form

A cell has room for one value. Changing a property also asks whether to inherit it, whether to drop overrides below and whether to change files that exist, and it is reviewed on its own. So **Edit** opens the form.

## One list

The server merges tasks and events, for the panel and the page alike. It keeps the last reading of the journal, so an update of the panel shows the events again without starting `journalctl`. An event repeats a task if pool and kind match and its time is within ten seconds of the start or end of the task. Pauses, resumes and failures stay.

## Errors and warnings

The bar counts the list of the dashboard with the function that builds it. One place decides about severity:

| Error                                                                                                                                                                | Warning                                                                                                                                                                                                   |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| a pool that was imported before and is missing, a pool that is not `ONLINE` with a failed disk or less redundancy, data errors, a schedule that failed or is stopped | any other pool that is not `ONLINE`, SMART findings, a nearly full pool, a checkpoint, a schedule that is late, skipped or without its target, a share, waiting parameters, everything that is unreadable |

A pool that is not always here and a [muted warning](../track-problems/specs/known-pools/spec.md) do not count.

The task stream already runs once for all open pages. It also renews the count once a minute and after a change, in the background, and tells the pages only if it changed. A page shows the last count and never waits for it. Without an open page nobody counts, and a count older than five minutes is left out. Without scripts only the dashboard renews it.
