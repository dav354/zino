# Appearance in the preview

## Context

[The base template](../../../../crates/zfsui/templates/base.html) sets `color-scheme: light dark` but uses literal text colors for success and failure. The common shell covers both login and explorer pages.

## Goals / Non-Goals

Use one semantic vocabulary for built-in views. Do not promise a stable public palette format or add a user settings service.

## Decisions

- Put light and dark defaults on the root. Map `--surface`, `--text`, `--muted`, `--border`, `--accent`, `--focus`, `--success`, `--warning` and `--error` to roles, not specific widgets. Use spacing variables for cells and navigation. Review token names with the first rendered examples. Keep text labels and visible focus independently of color.
- Default to System and Compact. Use labeled, keyboard-accessible native choices on explorer pages. Keep the system default usable on login and without scripts. Propose tab-local selection like the task panel, with only allowlisted names and safe defaults when storage fails. No arbitrary CSS input or account identifiers.
- Check normal text at 4.5:1 or better and essential control and focus contrast at 3:1 or better. Check stale rows after opacity and backgrounds are applied. Exercise zoom, keyboard navigation and forced colors separately.

## Palettes

The maintainer added 14 named palettes to this change after the review. Each sets `color-scheme` and the nine roles as fixed values on `:root[data-theme]`; the default light and dark roles use `light-dark()`. The palettes keep their original colors; only System, Light and Dark must reach 4.5:1 for text roles and 3:1 for focus. [ADR 0021](../../../../docs/decisions/0021-built-in-palettes.md) explains why. The theme list exists in the template, the script's allowlist and the stylesheet; a router test keeps them identical.

## Risks / Trade-offs

A dense table may need horizontal scrolling. Keep controls and status labels reachable. The panel and metrics changes touch the same styles; review the final token coverage against the merged templates.
