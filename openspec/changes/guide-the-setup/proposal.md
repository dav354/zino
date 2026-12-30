# Guide the setup

**Status: approved on 2026-12-30.** It follows [Configure Zino with files](../configure-with-files/proposal.md) and [notifications](../notify-about-problems/proposal.md), and builds on [ADR 0059](../../../docs/decisions/0059-setup-and-configurator.md).

## Why

The installation ends with a page of options in a manual. New operators do not see what is still missing, such as a scrub or a notification.

## What Changes

- **First visit**: a list on the dashboard of what a safe server still lacks, from its actual state, that can be dismissed.
- **`zino setup`** in the terminal: asks for the grants, viewers, an external address and notifications, and shows each file before it writes.
- **Configurator** on GitHub Pages that prints the same files and commands.
- **One JSON Schema** for all three.

Not in this change: creating pools, accounts or shares in the setup, and themes in the configurator.

## Capabilities

### New Capabilities

- `guided-setup`: [First visit, setup and configurator](specs/guided-setup/spec.md).

## Impact

One description of all options in the core. The page on GitHub needs its own approval before it goes public. See the [tasks](tasks.md).
