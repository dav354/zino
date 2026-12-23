# Rebuild the guest lab in Python

**Status: scope approved. Developed on its own branch; merge after the [dataset lifecycle acceptance](../add-dataset-lifecycle/tasks.md), which still uses the shell harness.**

## Why

The guest lab grew to about 1,750 lines of Bash and 400 lines of jq. A new end-to-end step had to be added in three places, a failed check named no values, and jq accepted reports in which a refusal probe was missing, because `null != 0` counts as refused. Every run also installed OpenZFS and its build tools again from live mirrors, so runs were slow and their package versions could differ.

## What Changes

- Replace the runner, the end-to-end guest and all jq checks with Python, using only the standard library. Playwright and the Rust tests stay.
- Keep the short native probes in Bash. They are lists of `zfs` and `zpool` commands.
- Prepare one Debian image with all packages and reuse it through a fresh overlay per run.
- Split the end-to-end run into independent scenarios.
- Format and lint Python and shell in `treefmt`.
- Not in this change: new test cases for zfsui, other distributions and CI runners.

## Capabilities

### New Capabilities

- `guest-lab`: [Disposable guests, a prepared image and strict report checks](specs/guest-lab/spec.md).

## Impact

`tests/vm`, `tests/checks`, `tests/fixtures`, the dev shell, `just check` and the smoke workflow. Python joins the development tools; nothing changes for the zfsui binary. See the [design](design.md) and [tasks](tasks.md).
