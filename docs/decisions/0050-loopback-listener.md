# 0050. Let systemd hold a loopback port and leave HTTPS to a proxy

**Status:** Accepted; used by [Install Zino](../../openspec/changes/install-zino/proposal.md)

## Context

`serve` speaks plain HTTP on `127.0.0.1:8080`. While it is stopped, another account on the host can take the port and show a copied sign-in page. Many operators want to open the interface in their network, where a password must not travel in plain text.

## Decision

- The package installs `zino.socket`. systemd binds `127.0.0.1:8080` before the service starts and keeps it during restarts and updates. `serve` takes over that one socket with a few lines of its own and refuses an address outside loopback.
- `serve --origin https://NAME` names one external address. Zino accepts it as host and origin and marks the cookie as secure. It ignores forwarded headers, so there is no list of trusted proxies to get wrong.
- HTTPS comes from a proxy on the same host, such as Caddy, nginx or `tailscale serve`. The package brings none. Without one, an SSH tunnel remains.

## Alternatives

- **HTTPS in Zino** would work without a second program. It needs `rustls`, certificates and their renewal, and either a browser warning for a certificate that nobody signed or a way to obtain one. Reconsider it if testers fail at the proxy.
- **Plain HTTP in the network** shows the password to everyone on it.
- **A normal listener with `--port`** needs no code, but leaves the port free during a restart.
- **A port below 1024** also keeps other accounts out, but needs a capability for the service and collides with other servers.
- **A Unix socket** excludes other accounts completely, but not every proxy setup and SSH client reaches it as easily. The run by hand [uses one](0057-foreground-socket.md).

## Consequences

Opening the interface from another computer needs a tunnel or a proxy, which is one step more than Cockpit or Proxmox VE. Other accounts on the host can still connect and guess passwords, and while they do, hardly anybody else gets to sign in ([design](../../openspec/changes/install-zino/design.md#sign-in)).

They can also steal a session: browsers send a cookie to every port of a host name. If the tunnel or a link leads the browser to another port of `127.0.0.1` or `localhost` where such an account listens, it receives the cookie of Zino. On a host with accounts you do not trust, use a proxy with `--origin` and open only that address: its cookie is marked as secure and belongs to another name.

Stopping Zino means stopping `zino.socket` too, or the next request starts it again. The port changes with `systemctl edit zino.socket`.
