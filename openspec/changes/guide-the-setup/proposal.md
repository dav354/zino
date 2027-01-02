# Guide the setup

**Status: approved on 2026-12-31.** It follows [notifications](../notify-about-problems/proposal.md), which are one entry of the list, and [ADR 0059](../../../docs/decisions/0059-setup-and-configurator.md).

## Why

The installation ends with a page of options in a manual. New operators do not see what is still missing, such as a scrub or a notification.

## What Changes

- **First visit**: a list on the dashboard of what a safe server still lacks, from its actual state, that can be dismissed.
- **Guide**: the online documentation leads from the package to a working server, with an example for each option.

Not in this change: a setup in the terminal, the configurator, a JSON Schema, and creating pools, accounts or shares from the list.

## Capabilities

### New Capabilities

- `guided-setup`: [First visit](specs/guided-setup/spec.md).

## Impact

The list reads what the dashboard reads already. Whether somebody dismissed it stands in the file of that person. See the [tasks](tasks.md).
