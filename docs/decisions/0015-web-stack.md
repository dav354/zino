# 0015. Serve the explorer with Axum, Tokio and Askama

**Status:** Accepted

## Context

The next 0.0.1 steps need an HTTP listener, a login form, in-memory sessions per [ADR 0013](0013-foreground-login.md), a JSON read API and one server-rendered page. The [technology choices](../../ARCHITECTURE.md#technology-choices) prefer Axum on Tokio and Askama templates but no ADR accepts them as production dependencies. [ADR 0001](0001-rust-single-binary.md) requires testing the binary on clean Debian without Nix. Operators run that binary and need no Rust toolchain, so the compiler version is a build-host detail. What matters is that the binary links Debian's glibc and `libpam.so.0` dynamically and contains no `/nix/store` paths; PAM loads its modules at runtime, which rules out a static musl build. Askama 0.15 and later need Rust 1.88, Axum 0.8 needs 1.80 and Tokio 1.54 needs 1.85.

## Decision

- Use `axum` 0.8, `tokio` 1 and `askama` 0.16 in `crates/zfsui`. Enable only the features the explorer uses: HTTP/1, forms, JSON, process, time, signal and a current-thread or small multi-threaded runtime.
- Set `rust-version` to 1.89, for the file locks of the standard library. Raise it when a dependency needs it or the standard library replaces unsafe code, as long as `rustc-web` in Debian 13 meets it. Develop with the pinned toolchain from the Nix shell.
- Build binaries for Debian in a Debian environment with any toolchain that meets `rust-version`. The guest uses `rustc-web` and `cargo-web` from Debian 13 `main` because they need no extra repository.
- Escape all HTML through Askama templates. Embed templates and static assets in the binary.
- Implement the session store from ADR 0013 in-tree: a token map in memory, 32 random bytes from `/dev/urandom`, cookies parsed from the request header. Do not add `tower-sessions` or `axum-extra` until a persistent or shared store is needed.
- Defer HTMX until a view needs partial updates.

## Alternatives

Limiting ourselves to Debian's default `rustc` 1.85 would pin Askama 0.14 from April 2025 or require hand-written HTML escaping, only to support building from source with that exact package. Nothing in the plan needs that; revisit it if zfsui ever enters the Debian archive. Hyper without Axum needs hand-written routing and extractors. `tower-sessions` adds abstractions over a store we keep in memory anyway.

## Consequences

The dependency tree grows by the Hyper and Tower stack, reviewed with `cargo deny` and `cargo audit`. Building from source needs Rust 1.89 or newer; on Debian 13 that is `rustc-web`, backports or rustup. A future managed service with several processes or restarts would need a different session store.
