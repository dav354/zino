# 0011. Run the experiment as a standalone application rather than a Cockpit module

**Status:** Accepted

## Context

If the only goal were to add ZFS screens to an existing Linux console, a Cockpit module would be a reasonable starting point. This experiment also tests how the management application itself behaves, from starting a process to removing it from a working NAS.

## Decision

Build and test zfsui as a standalone application. Owning the full application gives the experiment more behavior to exercise directly: foreground versus service startup, login and session handling, the privilege boundary, API and browser interaction, task recovery after restart, and removal. [ADR 0001](0001-rust-single-binary.md) covers how we distribute it.

## Alternatives

A Cockpit module could reuse the host console's login, session infrastructure and navigation. That would reduce implementation and maintenance work, but those parts of the experiment would then exercise Cockpit's choices rather than ours. Maintaining both frontends would split the test effort.

## Consequences

We own the security review, maintenance and end-to-end tests for those boundaries. A representative test starts a scrub outside zfsui, restarts the management process, reconnects the browser and verifies that the same scrub is still running. Revisit Cockpit only if the experiment's scope changes or evidence shows that owning these boundaries is no longer worth the cost.
