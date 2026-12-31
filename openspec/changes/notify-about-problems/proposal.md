# Notify about problems

**Status: approved on 2026-12-30.** It follows [Record a complete history](../record-history/proposal.md) and builds on [ADR 0054](../../../docs/decisions/0054-notifications.md).

## Why

A failed disk is noticed only by someone who opens the page.

## What Changes

- **Targets**: Apprise for mail, chat and push, and webhooks.
- **Rules**: which severity, category and object goes where, with a pause between repeats, quiet hours and maintenance windows.
- **Recovery**: whoever got the problem also gets its end.
- **Muted warnings** stay silent, a worse one does not.
- **Templates** for the text, with a preview from invented data.
- **Test** of a target, the last deliveries and a failed one apart from the problem itself.
- **Heartbeat** to an address of the operator, and `zino notify` for scripts.

Not in this change: direct SMTP, ntfy and MQTT, digests by day, and editing targets in the browser.

## Capabilities

### New Capabilities

- `notifications`: [Targets, rules, delivery and secrets](specs/notifications/spec.md).

## Impact

New sections in `/etc/zino/config.toml`, the dependency `minijinja`, and `apprise` and `curl` as suggested packages. The unit of `serve` may open connections. See the [tasks](tasks.md).
