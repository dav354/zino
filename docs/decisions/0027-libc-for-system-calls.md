# 0027. Declare Linux system calls through `libc`

**Status:** Superseded by [ADR 0045](0045-rustix-for-system-calls.md)

## Context

The helper resolves restore paths with `openat2`, publishes with `linkat`, peeks at its socket with `recv` and switches file-system credentials for permission checks. `serve` resolves accounts with `getpwuid_r`. Until now each module declared these functions, their structures and about forty constants by hand, some of them per architecture (`O_DIRECTORY`, `RESOLVE_*`, `MSG_PEEK`, syscall 437). A wrong constant compiles and fails only on the affected architecture or kernel. [ADR 0014](0014-pam-binding.md) kept PAM in-tree to avoid `bindgen` and stale wrapper crates; that reasoning does not apply to the C library itself.

## Decision

Use the `libc` crate for C library functions, system call numbers, structures and constants. It is already in `Cargo.lock` through Tokio, so the dependency adds no new code to the build. Keep the Linux-PAM declarations in [`pam.rs`](../../crates/web/src/pam.rs) as in ADR 0014, since `libc` does not cover libpam. Keep every `unsafe` block small and documented.

## Alternatives

- `rustix` offers safe wrappers for `openat2` and credentials but is a larger new dependency with its own release cadence.
- `nix` wraps more than we need and has changed its API between releases.
- Keeping hand-written declarations costs nothing to install but leaves architecture-specific constants unchecked.

## Consequences

Constants and structure layouts come from a widely reviewed source and follow each target architecture. A `libc` update can change a declaration; `cargo update` reviews cover it like any other dependency. Calls stay `unsafe` and keep their safety comments.
