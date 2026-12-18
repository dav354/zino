# 0010. Use Nix for development, not as a NAS prerequisite

**Status:** Accepted

## Context

Contributors need consistent tools for Rust, documentation and later guest tests. A repeatable developer setup must not force Nix or NixOS on Debian administrators.

## Decision

Pin nixpkgs, flake-parts and treefmt-nix in `flake.lock`. Use the default Linux shell for development, `just` for common checks and an optional lab shell for QEMU and Playwright. Keep `.envrc` opt-in. Test release artifacts in real Debian guests, not solely under NixOS.

## Alternatives

An unpinned list of host packages drifts. Installing browser and VM tooling in every shell imposes large downloads on documentation work. A NixOS-only test suite would miss Debian packaging and integration failures.

## Consequences

Review lock updates and evaluate both Linux architectures. Keep a plain Cargo build path when application code exists. Check the release artifact on a clean host for Nix store dependencies. A future NixOS module is a separate product decision.
