# Start, pause and stop scrubs and TRIM from the explorer

**Status: implemented for [0.3](../../../../ROADMAP.md#03--controlled-zfs-writes), reviewed and archived.** See [test evidence](evidence.md).

## Why

0.2 shows native work but cannot start or stop it. Scrub and TRIM controls prove the whole write path with operations that change no data: a privileged boundary, a plan built from fresh state, review, apply, refusal of stale plans and the result in the existing task panel.

## What Changes

- Add `zfsui helper`, started by the operator with `sudo` in a second terminal, as described in [ADR 0022](../../../../docs/decisions/0022-foreground-helper.md). It serves only the invoking account over a Unix socket and runs fixed `zpool` commands for an allowlist of typed operations.
- Offer start, pause, resume and stop for scrubs and start, suspend, resume and cancel for TRIM on the pool page and in task rows. Each opens a preview with the native command and the state it relies on; **Apply** runs it once.
- `serve --read-only` and a helper started with `--read-only` both refuse writes. Without a helper, the preview explains how to start one; reading is unchanged. The demo shows no controls.
- Not in this change: dataset writes (see [add-dataset-changes](../2026-12-20-add-dataset-changes/proposal.md)), CLI write commands, persistent helper units, OIDC roles and destructive operations.

## Capabilities

### New Capabilities

- `write-helper`: [The privileged boundary and its refusals](specs/write-helper/spec.md).
- `maintenance-controls`: [Scrub and TRIM control with plans](specs/maintenance-controls/spec.md).

### Modified Capabilities

- `explorer-access`: [Writes below the browser and the helper mode](specs/explorer-access/spec.md).

## Impact

New CLI mode, local socket protocol, POST routes, templates and guest harness steps. Tokio exposes `SO_PEERCRED` without a new runtime dependency. The guest confirmed the assumptions in ADR 0022. See [design](design.md) and [tasks](tasks.md).
