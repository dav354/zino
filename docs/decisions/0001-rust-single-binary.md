# 0001. Ship one Rust executable

**Status:** Accepted

## Context

An administrator should be able to add a web console to an existing Debian machine without deploying an application stack or fetching assets from the internet.

## Decision

Build the backend and CLI in Rust. Embed templates, styles, icons and client scripts in one executable per target. Separate runtime modes may use different OS identities. Keep OpenZFS, its kernel module and optional sharing services under OS management.

## Alternatives

A container stack simplifies some dependencies but complicates access to host devices and services. A separately deployed frontend introduces another artifact and version boundary. A single root web process is not required by single-file distribution.

## Consequences

Asset updates require a new build. Test the final binary on clean Debian without Nix or a frontend toolchain. Document native prerequisites; one executable does not mean a statically linked OS or a self-contained ZFS distribution.
