# 0060. Let scripts in with tokens of limited scope

**Status:** Accepted; used by [Open the write API](../../openspec/changes/open-the-write-api/proposal.md)

## Context

The API only reads, and only with the session of a person. A script should be able to take a snapshot before an update without knowing a password that also opens SSH.

## Decision

- A token belongs to a person, has a name, an end and scopes: `read`, or one operation on one object, such as `snapshot.create` on `tank/media` and below. It can never do more than the role of that person and the grants of the helper.
- It is made on the settings page or with `zino auth token` and shown once. Zino stores only its SHA-256 below `/var/lib/zino`; 256 random bits need no slow hash.
- It arrives only as `Authorization: Bearer`. A request with a token has no cookie, needs no form token and never opens a page.
- The write API uses the plans of the browser: a request makes a plan and gets the review as JSON, a second one applies it. Operations that need a typed name need it here too. Nothing destructive applies without a plan.
- An idempotency key on the second request makes a repeat harmless.
- The role is read again at each use, a revoked token stops at once, and each use that changes something names the token in the history.

## Alternatives

- **The password of the account** in a script opens the host.
- **Signed tokens without a store** cannot be revoked at once.
- **A socket with file permissions** serves scripts on the host well and is planned with the [stable API](../../ROADMAP.md#07--stable-api-and-monitoring-integrations).
- **One request for plan and apply** is shorter, but a script would then change something that nobody has looked at. An option for operations that can be undone may follow.

## Consequences

`serve` gets its first lasting secret store. Whoever reads the hashes cannot use them. A token in a script is as safe as that file. The paths stay `/api/v1` with a note that the write part can change until 0.7.
