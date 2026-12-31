# Tidy the daily pages

**Status: approved on 2026-12-30.** Follows the first use of all of 0.5 together.

## Why

The name of a property looked like a link to a page. Tasks and events of the journal stood in two tables with different columns, and a scrub appeared three times. Forms for NFS and SMB hid which option they set. What needs attention was only said on the dashboard.

## What Changes

- A property that can change has **Edit** at the end of its row. Its form changes only this property.
- Values start at the same place in every list and table of a page.
- Tasks and events are one list. **History** is in the menu and shows all of it.
- The forms for NFS and SMB use the names of the options.
- Notes use the width of the page and show commands as code.
- The bar of the task panel says on every page how many errors and warnings the dashboard lists.

Not in this change: enabling pool features, which needs an ADR and a grant.

## Capabilities

### Modified Capabilities

- `explorer-ui`: [Rows, one task list, notes and the bar](specs/explorer-ui/spec.md).
- `network-shares`: [Names of the options](specs/network-shares/spec.md).

## Impact

The helper, its protocol and its checks stay the same. No new dependency. See the [design](design.md), the [tasks](tasks.md) and the [evidence](evidence.md).
