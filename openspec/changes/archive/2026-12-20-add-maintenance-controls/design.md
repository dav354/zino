# Maintenance controls design

## Context

`serve` runs unprivileged and reads native state ([ADR 0016](../../../../docs/decisions/0016-observe-native-work.md)). Before this change the explorer refused every mutation. The [access rules](../../../specs/explorer-access/spec.md#requirement-read-only-enforcement-below-the-browser) now allow reviewed maintenance. The [write path](../../../../ARCHITECTURE.md#write-path) describes plans, confirmation and helper validation.

## Goals / Non-Goals

Prove the write path end to end with non-destructive pool operations. Do not add dataset writes, persistent units, multi-user roles or a CLI write interface yet.

## Decisions

- **Lab first.** In the Debian guest, record what `sudo` passes to the helper (`SUDO_UID`, `SUDO_USER`), whether a socket owned by the operator with mode `0600` plus an `SO_PEERCRED` check refuses other accounts and root-owned peers as intended, and which `zpool scrub` and `zpool trim` invocations need root. Review the results and ADR 0022 before writing the helper.
- **Lab results.** The [helper lab](../../../../tests/vm/README.md#sudo-and-the-helper-socket) confirmed the socket layout and peer check below and that scrub and TRIM need root. A full sudo rule lets the caller set any variable, including `SUDO_UID`; the helper therefore clears the child environment, uses absolute paths and prints the account it serves, and the docs recommend a rule for `zino helper` alone.
- **Socket and peers.** The helper creates `/run/zino/<uid>.sock` (directory `0755 root`, socket `0600` owned by the operator) and removes it on exit. It accepts a connection only if the peer UID equals the operator's. `serve` connects to the socket for its own UID. The helper refuses to start without sudo's UID, for UID 0, or when the socket already exists and answers.
- **Protocol.** One JSON request and one JSON response per connection, with `version: 1`. Operations: `scrub.start`, `scrub.pause`, `scrub.stop`, `trim.start`, `trim.suspend`, `trim.cancel` and `hello`. Each names the pool by name and GUID and carries the expected native state. Unknown fields, versions or operations are refused.
- **Validation in the helper.** It reads `zpool status -jpt` as root, checks that the pool exists with that GUID, that the name is a valid pool name that cannot be an option, and that the current scan or TRIM state equals the expected one and allows the operation. Then it runs one fixed argument vector, e.g. `/usr/sbin/zpool scrub -p -- tank`. It reports a sanitized result, never raw stderr. It logs operator UID, operation, pool and outcome to its terminal.
- **Plans in `serve`.** A control button posts to a preview route. `serve` builds a plan from a fresh reading: operation, pool, expected state, the native command and what it changes. The plan is stored in memory, bound to the session, single-use and valid for two minutes. **Apply** posts the plan ID; `serve` re-reads, refuses if anything differs and sends the request. The result page links to the task. Pause and stop are not destructive, so a typed confirmation is not required.
- **Read-only.** `serve --read-only` renders no controls and answers every write route with 403 without contacting the helper. `zino helper --read-only` answers `hello` and refuses all operations.
- **Without JavaScript.** Controls, preview and apply are plain forms. The task panel shows the outcome after reload.

## Risks / Trade-offs

A stale check narrows but cannot close the race with SSH: state can change between the helper's reading and the command. The helper re-reads after the command and reports what it observed. The socket serves an account, not a single `serve` process. Any local process under that UID can request the allowed operations while the helper runs. `sudo` users can already run `zpool` directly; the helper adds review and validation, not new power.
