# Report for support

**Status: approved on 2026-12-30.**

## Why

0.5 is the first release for people outside the project. When something fails there, the first questions are always the same: versions, pools, options, last errors. Asking for them one by one costs days, and pasted command output gives away names and serial numbers.

## What Changes

- **`zino support`** prints one text to standard output. It works while `serve` and the helper are stopped or broken, because that is when it is needed.
- **Contents:** versions of Zino, system, kernel, OpenZFS, Samba and systemd; state of the units and their options; topology, state and errors of the pools; numbers of datasets, snapshots and shares; how long each reading took; the last 200 journal lines of Zino, without the usage text that follows a wrong option.
- **Names are replaced:** `pool1`, `pool1/data3`, `disk2`, `person1`, `host1`, the same one everywhere in a report. `--names` keeps them.
- **Nothing is sent.** The operator reads the text and pastes it into an issue.

The report is built from known fields, not from raw output, so a new field of a native tool cannot leak. Only the journal lines are free text. They come last under a heading that asks to read them, and `--no-log` leaves them out.

Not in this change: a button in the browser, metrics, SMART values, configuration files, Markdown or BBCode. The [support bundle in 0.6](../../../docs/FEATURES.md#diagnostics) adds what turns out to be missing.

## Capabilities

### New Capabilities

- `support-report`: [Contents, replaced names and gaps](specs/support-report/spec.md).

## Impact

A command that only reads. No helper operation, grant or dependency. See the [tasks](tasks.md).
