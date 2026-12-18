# 0005. Own only dedicated native configuration fragments

**Status:** Accepted

## Context

A hand-written Samba configuration may use ordered includes, variables and settings zfsui cannot safely round-trip. Other tools may manage adjacent exports and service overrides.

## Decision

Read the effective configuration and its sources. Write only explicitly owned native fragments, such as a Samba include, an `exports.d` file or a systemd override. When a bootstrap include is missing, show the required manual step. Treat foreign resources as external and ambiguous or modified definitions as conflicts. Use native ZFS operations for properties, not drop-ins.

## Alternatives

Rebuilding whole files loses unknown settings. Forcing all shares through ZFS properties risks duplicating existing exports. Automatic adoption obscures ownership.

## Consequences

Some settings remain view-only. A change requires a diff, validation, conflict detection, safe replacement and effective-state verification. Never export an underlying directory when the intended dataset is absent. Removing the UI must preserve working native fragments and their includes.
