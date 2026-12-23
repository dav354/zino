# 0034. Keep server-rendered pages and add HTMX for the workspace

**Status:** Accepted; built with template includes instead of macros

## Context

The [interaction design](../UX.md) asks for a dense, Proxmox-like workspace: tree, tabs, toolbar, dialogs and a persistent task panel. The preview has the data and forms, but its stylesheet sits inside `base.html`, content is limited to 64 rem and every action opens a full page. Shares and wizards would multiply that. [ADR 0015](0015-web-stack.md) deferred HTMX until a view needs partial updates; tabs and dialogs do.

## Decision

- Keep Axum and Askama. Embed one pinned HTMX file for tabs, dialogs and form results. No Node build.
- Every action stays a plain form with its own URL. Without scripts it opens as a page; with scripts the same template fills a dialog.
- Move styles into embedded files for tokens, layout and components, and drop `unsafe-inline` for styles from the CSP. Configure HTMX so that it neither evaluates scripts nor injects styles.
- Build components as Askama macros: toolbar, tabs, property table, dialog, review, status and empty state. Use native `<dialog>` and small vanilla scripts where the browser is not enough.
- Draw small charts as SVG in the page. Evaluate a chart library only for metric history.

## Alternatives

- Svelte or React would suit heavy client state but add a second build, a JSON API for every view and a rewrite of the no-script path and its tests.
- Leptos or Dioxus keep Rust but ship WebAssembly and need the same rewrite.
- Vanilla JavaScript alone avoids HTMX but means writing its swapping, history and focus handling ourselves.

Reconsider a client framework if a planned view needs state that cannot live on the server, such as a drag-and-drop layout editor. The plan service of the [write path rebuild](../../openspec/changes/refactor-write-operations/design.md) keeps that possible.

## Consequences

HTMX becomes a reviewed, vendored asset with its own updates. Swapped content needs explicit focus and announcement handling. Playwright must cover each workflow with and without scripts.
