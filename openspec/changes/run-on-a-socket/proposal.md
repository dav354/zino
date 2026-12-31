# Run by hand on a socket

**Status: approved on 2026-12-30.** It builds on [ADR 0057](../../../docs/decisions/0057-foreground-socket.md).

## Why

Another account of the host can take the port of a run by hand and show a copied sign-in page.

## What Changes

- **A Unix socket** in the runtime directory of the account is the default of `zino serve`.
- **The printed command** connects through SSH.
- **`--port`** listens on loopback as before, with a line about the risk.

Not in this change: the service, whose port systemd holds, and a socket for scripts.

## Capabilities

### Modified Capabilities

- `explorer-access`: [Socket and port](specs/explorer-access/spec.md).

## Impact

Breaking for everybody who runs Zino by hand. No new dependency. See the [tasks](tasks.md).
