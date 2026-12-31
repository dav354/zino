# 0042. Limit connections with hyper directly

**Status:** Accepted

## Context

`axum::serve` sets no timer, so a client that sends nothing keeps its connection forever, and it accepts connections without a limit. Any process that reaches the port could use up the file descriptors of `serve`. Pages and native readings then fail, without a sign-in.

## Decision

Run our own accept loop with `hyper` and `hyper-util`. Allow 256 connections; further clients wait. Close a connection that does not send the head of its next request within 30 seconds. The body has another 30 seconds, after the checks of `Host` and `Origin` and before the handler runs. The timer of `hyper` covers only the head, so a middleware reads the whole body, which is at most one helper request long. `TCP_USER_TIMEOUT` lets the kernel close a connection whose client has read nothing for as long.

Both crates are already in the build through Axum. Use the HTTP/1 connection of `hyper`, because the automatic one of `hyper-util` adds HTTP/2 and the `h2` crate.

## Alternatives

- A wrapper around the listener needs no direct dependency, but cannot tell a slow client from a slow operation without tracking requests itself.
- A reverse proxy in front has such limits. The foreground run must not need one.

## Consequences

An update of Axum to another major version of `hyper` needs a matching change here. Another account on the host can still occupy all 256 places of a port while it keeps sending requests, but not those of the [socket](0057-foreground-socket.md) of a run by hand. There the kernel has no limit for unread answers, so the account can only lock out itself.
