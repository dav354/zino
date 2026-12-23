# 0042. Limit connections with hyper directly

**Status:** Accepted

## Context

`axum::serve` sets no timer, so a client that sends nothing keeps its connection forever, and it accepts connections without a limit. Any process that reaches the port could use up the file descriptors of `serve`. Pages and native readings then fail, without a sign-in.

## Decision

Run our own accept loop with `hyper` and `hyper-util`. Allow 256 connections; further clients wait. Close a connection that does not send the head of its next request within 30 seconds.

Both crates are already in the build through Axum. Use the HTTP/1 connection of `hyper`, because the automatic one of `hyper-util` adds HTTP/2 and the `h2` crate.

## Alternatives

- A wrapper around the listener needs no direct dependency, but cannot tell a slow client from a slow operation without tracking requests itself.
- A reverse proxy in front has such limits. The foreground run must not need one.

## Consequences

An update of Axum to another major version of `hyper` needs a matching change here. Another account on the host can still occupy all 256 places while it keeps sending; a Unix socket, planned in the roadmap, closes that.
