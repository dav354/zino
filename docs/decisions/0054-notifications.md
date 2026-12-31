# 0054. Deliver notifications through Apprise and webhooks

**Status:** Accepted; used by [Notify about problems](../../openspec/changes/notify-about-problems/proposal.md)

## Context

A failed disk is of little use on a page that nobody has open. Operators use mail, chat and push services, each with its own protocol and secrets. The [history](0053-history-in-the-journal.md) already decides when a problem begins and ends.

## Decision

- A notification follows from an entry of the history, never from a second check.
- Two kinds of targets: Apprise, through the native package `apprise`, and a webhook, an HTTPS request with a JSON body. Everything else goes through one of them.
- Targets, rules and message templates stand in `/etc/zino/config.toml` ([ADR 0052](0052-configuration-files.md)). Zino checks them and never writes that file. A file of a person holds none of them.
- A secret stands only as `credential:NAME`. systemd hands it to `serve` with `LoadCredential=`; it appears in no page, log, error text or command line.
- Send with `/usr/bin/apprise`, its configuration through an inherited file descriptor, and with `/usr/bin/curl --config -`. Both use the certificates and updates of the host. Without the program its targets show as unavailable.
- Try again after 1, 5, 30 and 120 minutes, then mark the message as failed in the history. Several messages for one target within a minute become one.
- An optional heartbeat calls one address after each complete look. It stays away if Zino, the host or the network is gone, and the service behind it raises the alarm.
- `zino notify` gives a message from a script to the running service. If that is stopped, it says so and fails.

## Alternatives

- **An HTTP client in Zino**, such as `reqwest` with `rustls`, needs no other program, but adds a TLS stack to update for a few requests a day.
- **Direct mail, ntfy or MQTT** is reached through Apprise. Kept as [later candidates](../../ROADMAP.md#later-candidates--retain-do-not-schedule-yet).
- **ZED's own notifications** survive the removal of Zino, but know only pools. They stay as the operator set them up, and the page names them.
- **A separate service** could send while `serve` is stopped, but then has nothing to report except that, which is the job of the heartbeat.

## Consequences

While `serve` is stopped nothing is sent. `serve` starts programs that open connections, so its unit needs access to the network, and the address of a webhook can point into the own network: only root sets it. MiniJinja is a new dependency for the templates.
