# 0002. Read the system as the source of truth

**Status:** Accepted

## Context

SSH, Ansible, native tools and the web interface may all change the same machine. A stale copy of intended configuration could undo an administrator's work.

## Decision

Read storage from OpenZFS and service configuration from native sources. Keep only zfsui preferences, disposable observations and optional history separately. Re-read before applying a plan and verify the actual result. Distinguish configuration on disk from active state.

## Alternatives

An authoritative SQLite inventory or periodic reconciliation against a desired-state database simplifies some queries but introduces import, drift and removal problems. A Git checkout is also not a live inventory.

## Consequences

Queries and conflict detection cost more. Missing or partial information must remain visible. Clearing caches or losing history must not alter storage. An external edit must appear on refresh without an import or write-back.
