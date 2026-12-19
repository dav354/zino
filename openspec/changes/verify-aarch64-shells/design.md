# Native shell verification

## Context

The lab image and guest scripts target amd64. Evaluating a derivation on another architecture cannot demonstrate a working shell or browser.

## Goals / Non-Goals

Verify the locked environment on native `aarch64-linux`. Do not emulate an amd64 KVM run or infer NAS support.

## Decisions

- **Default shell:** on native hardware, enter `nix develop` at the recorded revision and run `just check`. Require native flake checks, working Rust and PAM linkage, OpenSpec and fixture tests.
- **Lab shell:** enter `nix develop .#lab`, check the available QEMU, xorriso and Playwright tools, build with `cargo build --locked` and run the [local demo suite](../../../tests/vm/README.md#local-demo-without-a-guest). Require a real Chromium launch and no host storage queries.
- **Unavailable tool:** if a tool fails to build or launch, record the affected shell, package, revision and sanitized diagnostic. Distinguish a missing native package from lack of an amd64 guest. Do not silently drop packages or update the lockfile.

## Risks / Trade-offs

If native hardware is unavailable, leave verification open. A required packaging fix needs its own review and regression checks on both systems.
