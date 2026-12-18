# 0014. Call PAM through a minimal in-tree binding

**Status:** Accepted

## Context

[ADR 0013](0013-foreground-login.md) needs `pam_start`, `pam_authenticate`, `pam_acct_mgmt`, `pam_end` and a conversation callback that answers one password prompt. The [technology choices](../../ARCHITECTURE.md#technology-choices) named `pam` and `pam-client`. Both depend on the `pam-sys` 1.0 alpha, which runs `bindgen` and therefore needs libclang at build time. `pam` 0.8 was last released in 2023 and its default client feature pulls in `users` 0.10, which has three RustSec advisories. `pam-client` 0.5 was last released in 2022. `nonstick` 0.1.2 avoids `bindgen` but is an early release from a single maintainer and also covers the module API we do not need.

## Decision

Write a private module in `crates/zfsui` that declares the five Linux-PAM symbols and links `libpam`. Expose one safe function that takes the service, user name and password and returns success or a denial kind. No new crates.

- Keep every `unsafe` block in that module with a comment on the invariant it relies on. Answer only `PAM_PROMPT_ECHO_OFF`; fail the conversation on any other prompt type or a second password prompt. Allocate replies with `calloc` as PAM requires and never free memory PAM owns.
- Copy the password into a buffer that is zeroed after `pam_end`, including on error paths.
- Unit-test the conversation logic without PAM. Test the linked binding only in the Debian guest, against every scenario of the [access contract](../../openspec/changes/add-read-only-explorer/specs/explorer-access/spec.md).

## Alternatives

`pam` without default features still carries the alpha `pam-sys` and `bindgen`. `pam-client` adds the same build requirement to a dormant crate. `nonstick` is the most current crate; revisit it if it reaches a stable release or if we later need more of the PAM API. Loading `libpam` with `dlopen` would avoid a link-time dependency but adds more unsafe code for no current benefit.

## Consequences

We own a small amount of unsafe FFI code and must review it like a dependency. Building needs `libpam.so`: `libpam0g-dev` on Debian and Ubuntu, `pam` in the Nix shell. The binary requires `libpam.so.0` at runtime, which Debian installs by default. Other PAM implementations such as OpenPAM are out of scope until a port needs them.
