# Set explorer color and density

**Status: proposed for [0.2](../../../ROADMAP.md#02--watch-work-happen).**

## Why

The preview follows browser colors but hard-codes several status colors. Operators need readable warnings in light and dark environments and a choice of table spacing.

## What Changes

- Provide System, Light and Dark appearance and Compact or Comfortable spacing. Keep health, focus and stale states readable in each combination.
- Define the first internal semantic color and spacing tokens. Keep imported themes, saved user profiles and extension theming out of this change.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `explorer-ui`: [Appearance, density and accessibility](specs/explorer-ui/spec.md).

## Impact

Shared templates, embedded CSS and script, [UX guide](../../../docs/UX.md#color-and-layout-api) and browser tests. No configuration parser, external fonts or API change. See [design](design.md) and [tasks](tasks.md).
