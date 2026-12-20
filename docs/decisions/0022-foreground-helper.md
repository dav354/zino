# 0022. Run the write helper in the foreground with sudo

**Status:** Accepted

## Context

0.3 adds the first storage writes. [ADR 0004](0004-privilege-separation.md) keeps HTTP unprivileged and puts operations that native permissions cannot cover behind a separate helper on a restricted Unix socket. Pool commands such as `zpool scrub` and `zpool trim` need root; `zfs allow` delegates only dataset permissions, and mounting on Linux needs root as well. The installer that would provide a persistent helper unit is planned for 0.5. Until then the only deployment is a foreground `serve` started by the operator ([ADR 0013](0013-foreground-login.md)).

## Decision

- The operator starts `sudo zfsui helper` in a second terminal. It runs as root in the foreground, installs and persists nothing, and stops with Ctrl-C or SIGTERM.
- It serves only the account that invoked `sudo`, as reported by `SUDO_UID`, and prints that account at startup. It refuses to start without that information and never serves root. It listens on `/run/zfsui/<uid>.sock` (mode `0600`, owned by that account) and checks every connecting peer's UID with `SO_PEERCRED`, since root passes the file mode.
- It clears the child environment and runs commands by absolute path with a fixed `PATH` and `LC_ALL`; no caller-supplied environment variables reach them. Documentation recommends a sudoers rule for `zfsui helper` alone: unlike `ALL`, such a rule refuses caller-set variables, including `SUDO_UID`.
- It accepts a small, versioned set of typed operations. For each it validates the target against a fresh native reading, maps it to a fixed executable and argument vector and refuses anything else. No shell, paths or generic commands.
- `serve` sends writes only when started without `--read-only` and only for a signed-in session. The helper refuses all writes when started with `--read-only`. Without a running helper, writes fail with an explanation, and reading works as before.

## Alternatives

Running `serve` as root makes every web bug a root bug. A sudoers rule for selected `zpool` commands is a general command channel that zfsui cannot validate. Delegating with `zfs allow` avoids root for datasets but cannot cover scrub, TRIM or mounts. Waiting for the installer would postpone every write until 0.5.

## Consequences

The operator needs sudo rights and a second terminal. The helper is as trustworthy as its validation, so every operation needs refusal tests for wrong peers, wrong targets, stale plans and read-only mode. The [guest lab](../../tests/vm/README.md#write-helper-for-03) confirmed the peer check, the socket permissions and that scrub and TRIM need root. The [end-to-end run](../../tests/vm/README.md#the-explorer-end-to-end) verified this with the actual helper. The lab also showed that a full sudo rule lets the caller set `SUDO_UID`; such a caller is root-equivalent, so the helper cannot add a boundary there and only makes its choice visible. The 0.5 installer will run the same helper as a systemd unit.
