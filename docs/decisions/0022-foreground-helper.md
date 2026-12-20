# 0022. Run the write helper in the foreground with sudo

**Status:** Proposed

## Context

0.3 adds the first storage writes. [ADR 0004](0004-privilege-separation.md) keeps HTTP unprivileged and puts operations that native permissions cannot cover behind a separate helper on a restricted Unix socket. Pool commands such as `zpool scrub` and `zpool trim` need root; `zfs allow` delegates only dataset permissions, and mounting on Linux needs root as well. The installer that would provide a persistent helper unit is planned for 0.5. Until then the only deployment is a foreground `serve` started by the operator ([ADR 0013](0013-foreground-login.md)).

## Decision

- The operator starts `sudo zfsui helper` in a second terminal. It runs as root in the foreground, installs and persists nothing, and stops with Ctrl-C or SIGTERM.
- It serves only the account that invoked `sudo`, as reported by sudo. It refuses to start without that information and never serves root. It listens on a socket under `/run` that only this account can reach and checks every connecting peer's UID with `SO_PEERCRED`.
- It accepts a small, versioned set of typed operations. For each it validates the target against a fresh native reading, maps it to a fixed executable and argument vector and refuses anything else. No shell, paths or generic commands.
- `serve` sends writes only when started without `--read-only` and only for a signed-in session. The helper refuses all writes when started with `--read-only`. Without a running helper, writes fail with an explanation, and reading works as before.

## Alternatives

Running `serve` as root makes every web bug a root bug. A sudoers rule for selected `zpool` commands is a general command channel that zfsui cannot validate. Delegating with `zfs allow` avoids root for datasets but cannot cover scrub, TRIM or mounts. Waiting for the installer would postpone every write until 0.5.

## Consequences

The operator needs sudo rights and a second terminal. The helper is as trustworthy as its validation, so every operation needs refusal tests for wrong peers, wrong targets, stale plans and read-only mode. A guest lab must confirm peer checks, socket permissions and the required privileges before this decision is accepted. The 0.5 installer will run the same helper as a systemd unit.
