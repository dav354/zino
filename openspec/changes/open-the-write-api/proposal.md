# Open the write API

**Status: approved on 2026-12-30.** It builds on [ADR 0060](../../../docs/decisions/0060-automation-tokens.md).

## Why

A script cannot use Zino. It has to know a password that also opens a shell, or call `zfs` as root beside Zino.

## What Changes

- **Tokens** with a name, an end and a narrow scope, made on the settings page or with `zino auth token`.
- **Plan and apply over JSON** for what the browser can do, with the same checks.
- **An OpenAPI description** from the code.

Not in this change: a stable contract, which comes with 0.7, webhooks into Zino, and tokens for viewers' pages.

## Capabilities

### New Capabilities

- `automation-api`: [Tokens, plans and repeats](specs/automation-api/spec.md).

## Impact

A file of token hashes below `/var/lib/zino`. No operation of the helper changes. See the [tasks](tasks.md).
