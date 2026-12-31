# Improve daily use

**Status: approved on 2026-12-27.** Follows a usability review of the interface before 0.5.

## Why

The dashboard called a disk with SMART findings healthy and said nothing about a share that is not mounted. A share that allows writing did not let anybody write until the operator also found the permissions. A path copied from a file manager was refused. Several refusals named no field or lost what was entered.

## What Changes

- **Needs attention:** one list on top of the dashboard for pools, disks, shares, schedules and parameters, which also says what could not be read.
- **Sharing over SMB** proposes the permission that the chosen accounts lack, visible in the form and in the review.
- **Take snapshot** proposes a name with the time of the host.
- **Restore a file** takes a full path, names the copy after the day of the snapshot, and returns every refusal to the filled form.
- **Shares:** address for clients, **Add share** and **Take over** on the Shares page, one change can leave the draft, **Discard** asks first.
- **Errors at the field**, a record size as text, focus and menus by keyboard, and a folded task panel in small windows.

Not in this change: new rights for the helper. The proposed permission uses the plan and the grant of **Owner and permissions**.

## Capabilities

### Modified Capabilities

- `explorer-ui`: [Attention list, dialogs and small windows](specs/explorer-ui/spec.md).
- `disk-health`: [One verdict everywhere](specs/disk-health/spec.md).
- `dataset-lifecycle`: [Restore and rollback](specs/dataset-lifecycle/spec.md).
- `dataset-changes`: [Snapshot name, record size and errors](specs/dataset-changes/spec.md).
- `network-shares`: [Permission, address and draft](specs/network-shares/spec.md).

## Impact

The helper only gains two reasons, for a missing file and a missing directory. Its checks stay the same. No new dependency. See the [tasks](tasks.md) and the [evidence](evidence.md).
