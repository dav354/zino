# 0057. Listen on a Unix socket when run by hand

**Status:** Accepted; used by [Run by hand on a socket](../../openspec/changes/run-on-a-socket/proposal.md)

## Context

A run by hand listens on `127.0.0.1:8080`. While it is stopped, another account of the host can take the port and show a copied sign-in page. While it runs, that account can connect and guess passwords. Browsers also send a cookie to every port of a host name. For the service, [systemd holds the port](0050-loopback-listener.md).

## Decision

- `serve` without options listens on `/run/user/UID/zino.sock`, a socket with mode `0600` in the runtime directory of the account. It prints the command to connect.
- The way there is `ssh -L 8080:/run/user/UID/zino.sock HOST`. On the same computer, and without a runtime directory, `--port` listens on loopback as before, with a line about the risk.
- The peer of each connection must be the account itself or root.
- The service keeps its port.

## Alternatives

- **The port as today** needs no change of habit, but keeps the gaps above.
- **A secret in the address**, as Jupyter prints it, ends up in histories and logs.
- **An abstract socket** has no permissions.

## Consequences

The command to connect changes for everybody who runs Zino by hand, so it is a breaking change in the changelog. Browsers cannot open a Unix socket, so a desktop needs `--port` or SSH to itself. The end of the tunnel is a port on the other computer, where the same questions apply.
