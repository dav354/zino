# 0021. Ship built-in palettes with their original colors

**Status:** Accepted

## Context

Operators asked for the palettes they use elsewhere: Nord, Dracula, Gruvbox, Rosé Pine, GitHub, Catppuccin, Solarized, Tokyo Night and One Dark. Zino uses muted text and status colors to carry information, such as stale values, warnings and denied reads. Some palettes place these roles below WCAG's 4.5:1 against their background. One Dark's comment gray reaches 2.32:1, Rosé Pine Dawn's gold 2.05:1 and Nord's red 3.05:1. The [UX guide](../UX.md#color-and-layout-api) planned operator-supplied TOML themes and palette imports later.

## Decision

- Build 14 palettes into the stylesheet as fixed values for eight roles: surface, text, muted, border, focus, success, warning and error. An accent role was dropped with the [rebuilt interface](0034-interface-foundation.md), where color stands only for state and measurements. No theme files, imports or operator CSS yet.
- Use each palette's own colors unchanged. Its authors chose them together; adjusting single roles would make the palette look wrong to people who know it.
- System, Light and Dark remain Zino's own appearance and meet 4.5:1 for text roles and 3:1 for focus. Every palette's main text meets 4.5:1; other roles keep whatever their palette gives them.
- Never rely on color alone: stale tasks say "(stale)", failed sections carry a sentence and health shows its native word.

## Alternatives

Adjusting the failing roles toward white or black keeps every ratio above the target but changes colors such as Rosé Pine Dawn's gold visibly. Shipping only light and dark postpones a request that costs a few CSS rules. Loading themes from files needs a schema and configuration, which are 0.5 work.

## Consequences

Operators who need strong contrast choose System, Light or Dark. In some palettes, muted and warning text are harder to read. A browser test checks the main text of every palette and all roles of the three own appearances. Browsers without `light-dark()` (before Chromium 123, Firefox 120 and Safari 17.5) show their default colors for those three. When TOML themes arrive in 0.5, the built-in palettes become theme files in that format instead of a second path; imported themes are likewise shown as defined.
