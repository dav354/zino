# 0045. Make Linux system calls through `rustix`

**Status:** Accepted

## Context

With `libc`, every system call is an `unsafe` block with its own pointers, sizes and `errno` handling. The helper, which runs as root, had eight of them. Most only opened, linked or checked a file.

## Decision

Use `rustix` for system calls that the standard library lacks. Its functions are safe, take borrowed descriptors and typed flags, and return the error. Enable only the features in use.

Keep `libc` for what `rustix` does not cover: `SO_PEERGROUPS`, `getpwuid_r` and the other lookups of accounts and groups, the C allocator for PAM replies, `fcntl` on the descriptor number that systemd passes, and constants that the standard library takes as plain integers. Linux-PAM stays as in [ADR 0014](0014-pam-binding.md).

`rustix` has no `setfsuid`. The write check of [ADR 0025](0025-file-access-in-snapshots.md) therefore sets the effective IDs of its scoped thread, and the file-system IDs follow. The `rustix` functions change only the calling thread. The real and saved IDs stay root's, so the peer cannot signal the thread. Different real and effective IDs also matter for `accessat`: without `faccessat2` it would otherwise check the real IDs, which are root's. Now it fails, and the check refuses.

## Alternatives

- Staying with `libc` avoids a dependency, but leaves each call's pointers and sizes to review.
- Declaring the functions and constants by hand needs no crate, but a wrong constant fails only on the affected architecture or kernel.
- `nix` covers similar calls, but wraps more than we need and has changed its API between releases.
- Setting the file-system IDs through `libc` and checking with `accessat` would answer for root on a kernel or sandbox without `faccessat2`.

## Consequences

The build gains `rustix` and `linux-raw-sys`. On x86-64 and AArch64, `rustix` enters the kernel directly instead of through the C library, so its `unsafe` code becomes part of what we trust. It needs Rust 1.65, well below our minimum.
