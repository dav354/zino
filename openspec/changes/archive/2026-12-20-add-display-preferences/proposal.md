# Set explorer color and density

**Status: implemented for [0.2](../../../../ROADMAP.md#02--watch-work-happen), reviewed and archived.** See the [scenario evidence](evidence.md).

## Why

The preview follows browser colors but hard-codes several status colors. Operators need readable warnings in light and dark environments and a choice of table spacing.

## What Changes

- Provide System, Light and Dark appearance, 14 built-in palettes and Compact or Comfortable spacing. Keep health, focus and stale states readable in each combination.
- Palettes: Nord, Dracula, Gruvbox Dark and Light, Rosé Pine and Dawn, GitHub Dark and Light, Catppuccin Mocha and Latte, Solarized Dark and Light, Tokyo Night and One Dark. Palettes keep their original colors, as [ADR 0021](../../../../docs/decisions/0021-built-in-palettes.md) records.
- Define the first internal semantic color and spacing tokens. Keep imported or operator-defined themes, saved user profiles and extension theming out of this change.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `explorer-ui`: [Appearance, density and accessibility](specs/explorer-ui/spec.md).

## Impact

Shared templates, embedded CSS and script, [UX guide](../../../../docs/UX.md#color-and-layout-api) and browser tests. No configuration parser, external fonts or API change. See [design](design.md) and [tasks](tasks.md).
