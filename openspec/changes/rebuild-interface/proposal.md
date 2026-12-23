# Rebuild the interface as a storage workspace

**Status: scope approved as the first change of [0.4](../../../ROADMAP.md#04--interface-and-native-file-sharing). Starts after section 4 of the [write path rebuild](../refactor-write-operations/tasks.md), which separates plans from HTML.**

## Why

The preview proves the behavior but looks like a plain document: narrow tables, long pages and a full page load for each action. The [interaction design](../../../docs/UX.md) describes a dense workspace close to Proxmox VE, but no milestone delivered it. Shares and wizards add many forms, so the shared layout has to come first.

## What Changes

- Use the full window: resource tree, tabs per resource, contextual toolbar and the existing task panel.
- Open actions, reviews and results in dialogs. The same forms work as pages without scripts.
- Move styles into embedded files with a small set of components and add tokens for raised surfaces, storage health and charts.
- Add sortable tables, a tree filter, a context menu, a settings page and charts with metric history in memory.
- Review and apply several property changes of one dataset together.
- Show zfsui's own operations, such as a created snapshot, in the task panel with their result.
- Remove the demo command. Browser tests run the real server over an invented NAS.
- Not in this change: new storage operations, theme files, metrics on disk, onboarding and a JSON write API.

## Capabilities

### Modified Capabilities

- `explorer-ui`: [Workspace, dialogs, tables and charts](specs/explorer-ui/spec.md).
- `explorer-access`, `maintenance-controls`: [No demo command](specs/explorer-access/spec.md).
- `dataset-changes`: [Several property changes in one review](specs/dataset-changes/spec.md).
- `live-metrics`: [History in memory](specs/live-metrics/spec.md).
- `task-observation`: [Results of zfsui operations](specs/task-observation/spec.md).

## Impact

Templates, styles, scripts, CSP and browser tests. Adds HTMX as an embedded asset ([ADR 0034](../../../docs/decisions/0034-interface-foundation.md)). See the [design](design.md) and [tasks](tasks.md).
