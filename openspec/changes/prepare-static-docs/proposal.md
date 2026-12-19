# Prepare a static preview guide

**Status: proposed for [0.2](../../../ROADMAP.md#02--watch-work-happen). Publication requires separate approval.**

## Why

The README deliberately previews 1.0. Operators need a short path to what they can run today without mistaking design examples for available commands.

## What Changes

- Build a static guide from reviewed content. Cover the local demo on a developer laptop or VM, read-only foreground use, sign-in, journal limitations, troubleshooting and tested environments.
- Keep plans clearly labeled. No online demo, exported interactive replica, configurator, release download or deployment in this change.

## Capabilities

### New Capabilities

- `preview-docs`: [Static guide accuracy and isolation](specs/preview-docs/spec.md).

### Modified Capabilities

None.

## Impact

Documentation and build tooling only. No NAS dependency. Review a local build before making any Pages decision. See [design](design.md) and [tasks](tasks.md).
