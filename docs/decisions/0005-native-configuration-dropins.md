# 0005. Own only dedicated native configuration fragments

**Status:** Accepted

## Context

A hand-written Samba configuration may use ordered includes, variables and settings Zino cannot safely round-trip. Other tools may manage adjacent exports and service overrides.

## Decision

Read the effective configuration and its sources. Write only explicitly owned native fragments, such as a Samba include, an `exports.d` file or a systemd override. When a bootstrap include is missing, show the command that adds it. `zino install` offers the same step: it shows the diff and, once confirmed, appends `include = /etc/samba/zino.conf` to the end of `smb.conf`, because settings after an include would belong to its last share. The web interface and the helper never edit that file. Treat foreign resources as external and ambiguous or modified definitions as conflicts. Use native ZFS operations for properties, not drop-ins.

## Alternatives

Rebuilding whole files loses unknown settings. Forcing all shares through ZFS properties risks duplicating existing exports. `sharenfs` and `sharesmb` also travel with a replicated pool to the next host and allow one set of options for all clients. Samba's registry hides the shares in a database that no editor sees. Automatic adoption obscures ownership.

## Consequences

Some settings remain view-only. A change requires a diff, validation, conflict detection, safe replacement and effective-state verification. Never export an underlying directory when the intended dataset is absent. Removing the UI must preserve working native fragments and their includes.
