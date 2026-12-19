# Task panel design

## Context

[The layout](../../../../crates/zfsui/templates/layout.html) renders the current tasks and a link to `/history`. [The stylesheet](../../../../crates/zfsui/templates/base.html) already uses `resize: vertical` and a 40vh ceiling. [The panel script](../../../../crates/zfsui/static/tasks.js) updates the first table body it finds and owns the page's event stream and keepalive timer.

## Goals / Non-Goals

Keep the selected resource in view while checking recent maintenance events. Reuse the server-rendered fallback. Do not fetch a second HTML page, stream logs or change the [session policy](../../../../docs/decisions/0018-visible-panel-activity.md).

## Decisions

- **Keep the header in view.** Put the stream status, collapse button and view controls outside the scrolling content. Use native buttons with accessible names, `aria-expanded` for collapse and `aria-pressed` for Tasks and History. Hide inactive content from the tab order. Keep the existing History link as a full-page option. Only expose scripted controls when ready.
- **Resize from the top.** A bottom-anchored panel needs a handle on its upper edge. Use one focusable horizontal separator with a name, range and current value. Pointer drag and Up/Down change the same height. Bound the height to leave room for the main view, including after viewport changes. Collapse hides the body and separator without overwriting the expanded height.
- **Remember layout, not content.** Store only the requested height and collapse flag in `sessionStorage`, scoped by mode. Unlike `localStorage`, this needs no shared browser preference or account identifier. Validate restored values. If storage is blocked, keep controls usable for the current page. Start each page on Tasks so moving through the tree never triggers inline journal reads.
- **Load a snapshot on demand.** On each switch to History fetch `GET /api/v1/history` once. Match the [full page](../../../../crates/zfsui/src/view.rs) by reversing the API entries and displaying time, source, unit or pool, and message as text. Clear previous rows before loading. Distinguish `history.error` even on HTTP 200 from an empty `history.data`. On 401 prompt for sign-in. Never show raw error bodies. Ignore superseded responses.
- **Keep one stream.** Target the task table explicitly. Changing the view or collapsing the panel does not close or recreate the event source or timer. Collapsing and reopening on the same page preserves the current view without triggering another fetch. Page visibility, not panel height, governs keepalives.

## Risks / Trade-offs

History is a snapshot while tasks stay live. Label the snapshot separately from the stream status and let the operator reopen History to refresh it. The demo and guest tests currently forbid all buttons or expect only Sign out. Narrow those assertions to permit only the expected presentation controls while retaining the read-only and demo isolation checks.
