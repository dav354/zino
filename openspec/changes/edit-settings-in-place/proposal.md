# Edit settings in place

**Status: approved on 2026-12-30.** Settings change directly in their table, the same way everywhere.

## Why

A module parameter opened a dialog for one field, the limits of the ARC had a button with a form of their own, and the settings of the NFS server went from a third form straight to the review. Whoever changes several values opened, saved and closed a dialog for each.

## What Changes

- A running value of the ARC limits, the module parameters and the NFS server turns into its field in the same cell, with **Edit** at the end of the row or a double click on it.
- Changed rows show the old and the new value and can leave the draft one by one.
- The settings of the NFS server get a draft with its own bar, review and discard.
- The dialogs for these values and the button **Change ARC limits** are gone. Without scripts, each value has a page with the same field.

Accounts, exports and SMB shares keep their forms.

## Capabilities

### Modified Capabilities

- `explorer-ui`: [Values change in their cell](specs/explorer-ui/spec.md).
- `network-shares`: [Draft of the NFS server settings](specs/network-shares/spec.md).

The module parameters themselves are specified in [edit module parameters](../edit-module-parameters/proposal.md).

## Impact

The helper, its protocol and its checks stay the same. No new dependency. See the [design](design.md), the [tasks](tasks.md) and the [evidence](evidence.md).
