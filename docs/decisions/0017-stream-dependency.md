# 0017. Use futures-util for server-sent events

**Status:** Accepted

## Context

[ADR 0015](0015-web-stack.md) admits Axum, Tokio and Askama. The [0.2 task panel](../../ROADMAP.md#02--watch-work-happen) streams tasks with Axum's SSE response, which takes a `futures_core::Stream`. Neither Axum nor Tokio re-export a way to build one from a channel. `futures-util` and `futures-core` 0.3 are already in `Cargo.lock` through Axum.

## Decision

Add `futures-util` 0.3 as a direct dependency of `crates/zfsui` with default features off and only `std` enabled. Build each subscriber's stream with `stream::unfold` over the Tokio channels. Do not add `tokio-stream` or `async-stream`.

## Alternatives

A hand-written `Stream` on top of `futures-core` alone needs custom poll code and its own tests. `tokio-stream` offers a ready `BroadcastStream` but adds a crate to the lock file.

## Consequences

No new crate enters the build. Review `futures-util` with `cargo deny` and `cargo audit` like the rest of the Axum stack. Raising its features needs a new review.
