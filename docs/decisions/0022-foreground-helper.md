# 0022. Run the write helper in the foreground with sudo

**Status:** Accepted; [ADR 0031](0031-roles-in-serve.md) adds roles for the managed service

## Context

[ADR 0004](0004-privilege-separation.md) keeps HTTP unprivileged and puts what native permissions cannot cover behind a helper on a restricted Unix socket. `zpool scrub`, `zpool trim` and mounting need root; `zfs allow` delegates only dataset permissions. Until the 0.5 installer provides a unit, the only deployment is a `serve` that the operator starts ([ADR 0013](0013-foreground-login.md)).

## Decision

**Start and peer**

- The operator starts `sudo zino helper` in a second terminal. It runs as root in the foreground, installs nothing and stops with Ctrl-C or SIGTERM.
- It serves only the account in `SUDO_UID`, prints that account at startup and refuses to start without one or for root.
- It listens on `/run/zino/<uid>.sock` (mode `0600`, owned by that account) and checks each peer with `SO_PEERCRED`, because root passes the file mode.
- Commands run by absolute path with a cleared environment, a fixed `PATH` and `LC_ALL`. The recommended sudoers rule names `zino helper` alone: unlike `ALL`, it refuses variables set by the caller, including `SUDO_UID`.

**Requests**

- The helper accepts a small set of typed operations. It checks each target against its own fresh reading, maps it to a fixed argument vector and refuses everything else. No shell, path or generic command.
- The protocol is internal. `serve` and the helper come from the same build, and a version mismatch asks to restart both. Other tools get their own interface in 0.7, never this socket.
- A response carries `read_only`, an optional refusal `reason` and exactly one typed `payload`. A failed operation can still carry a payload, for example the rows read after a failed change. The client rejects a payload of the wrong kind.

**Grants**

- The helper resolves its grants once at startup into one set and checks every request as operation and resource against it. Scrub, TRIM and reading SMART data need no named grant. Today the set holds at most one [dataset grant](0023-dataset-write-scope.md); pools and disks would join the same set.
- A dataset request names the grant it was planned under. The helper refuses it unless that exact grant, with its name and GUIDs, is in the set and every resource lies inside it. A scope request lists all grants, and `serve` picks the narrowest one that covers the dataset.
- The 0.5 service fills the set from configuration instead of flags.

**Read-only:** `serve` sends writes only without `--read-only` and for a signed-in session. A helper with `--read-only` refuses every change. Without a helper, writes fail with an explanation and reading works.

## Alternatives

- `serve` as root makes every web bug a root bug.
- A sudoers rule for selected `zpool` commands is a general command channel that Zino cannot validate.
- `zfs allow` avoids root for datasets but not for scrub, TRIM or mounts.
- Waiting for the installer would postpone every write until 0.5.
- Optional response fields instead of one payload need a consistency check for every new field.
- One request type per operation makes the dispatcher larger without adding checks.
- One optional field per kind of grant scatters authorization across operations.
- Checking roles only in `serve` would trust the HTTP process.

## Consequences

The operator needs sudo rights and a second terminal. The helper is as trustworthy as its validation, so every operation needs refusal tests for wrong peers, wrong targets, stale plans and read-only mode. The guest confirmed the [sudo and socket behavior](../../tests/vm/README.md#sudo-and-the-helper-socket) and the [actual helper](../../tests/vm/README.md#browser-scenarios). A caller with a full sudo rule can set `SUDO_UID`, but is equivalent to root already; the printed account makes the choice visible.
