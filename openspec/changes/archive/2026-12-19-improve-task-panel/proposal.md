# Read task history without leaving a dataset

**Status: implemented for [0.2](../../../../ROADMAP.md#02--watch-work-happen), reviewed and archived.** See the [scenario evidence](evidence.md).

## Why

Checking a scrub's journal entries currently takes the operator away from the selected pool or dataset. The [task panel](../../../../openspec/specs/explorer-ui/spec.md#requirement-task-panel-on-every-page) can already resize in some browsers, but loses its height on every page load and cannot collapse.

## What Changes

- Offer Tasks and History in the bottom panel. Keep live tasks up to date while the operator reads the existing ZED and systemd history. Keep the full [History page](../../../../crates/web/templates/history.html) available without JavaScript.
- Let operators collapse, expand and resize the panel with a pointer or keyboard. Keep the connection status visible.
- Remember height and collapsed state in the current browser tab. On navigation or reload select Tasks. Load inline history only when requested.

No general system log, journal polling, task controls, new permissions or user profiles. The [0.5 layout preferences](../../../../ROADMAP.md#05--installation-maintenance-and-first-external-testers) remain separate.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `explorer-ui`: [Panel layout and on-demand history](specs/explorer-ui/spec.md).

## Impact

Changes to the shared explorer layout, embedded styles, panel script and tests. Reuse the [preview API](../../../../docs/INTEGRATIONS.md#preview-task-stream), session policy and demo fixtures. No new dependencies, routes, host reads or API fields are needed. See [design](design.md) and [tasks](tasks.md).
