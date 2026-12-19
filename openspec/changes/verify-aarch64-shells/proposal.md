# Verify both developer shells on native aarch64 Linux

**Status: blocked on a native aarch64 Linux developer machine.**

## Why

The [flake](../../../flake.nix) declares both Linux architectures, but a default x86_64 check skips the other system. This is the outstanding [development environment](../../../docs/decisions/0010-nix-development-environment.md) check from 0.1.

## What Changes

Record native shell, tool and synthetic browser results against the pinned lockfile. Correct the developer instructions if necessary. No new runtime or platform support claim.

## Capabilities

Evidence-only change (`skip_specs`). See the [verification scenarios](design.md). No product requirement changes.

## Impact

Developer documentation and test evidence. [Tasks](tasks.md) are independent of GitHub and of the amd64 guest.
