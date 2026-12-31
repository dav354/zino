# Show native errors

**Status: approved on 2026-12-30.** It builds on [ADR 0058](../../../docs/decisions/0058-native-error-text.md).

## Why

When `zfs`, `exportfs` or `setfacl` refuses something that Zino did not foresee, the page says only that the command failed. The operator has to repeat it in a shell to see why.

## What Changes

- **The text of the command** below the explanation of Zino, for every failed change.
- **The same text** in the task and in the history.

Not in this change: translations of native messages and the output of commands that worked.

## Capabilities

### Modified Capabilities

- `write-helper`: [Error text of a write](specs/write-helper/spec.md).

## Impact

The helper opens one unnamed file for each write. No new dependency. See the [tasks](tasks.md).
