# 0031. Enforce roles in serve, the maximum in the helper

**Status:** Accepted for the 0.5 managed service; amends [ADR 0025](0025-file-access-in-snapshots.md) and [ADR 0022](0022-foreground-helper.md)

## Context

In the foreground deployment the helper's peer is the person who signed in. In the [managed service](../FEATURES.md#commands-and-installation) every request comes from the service account `zino`, whoever is using the browser. The helper then cannot tell a Viewer from an Administrator. ADR 0025 checks whether the peer could write the restore target. For the service account that answer is meaningless, and an OIDC user may have no Unix account at all.

## Decision

- `serve` keeps the role of the signed-in person with the session and authorizes every operation before it builds or applies a plan. [ADR 0049](0049-service-account-and-grants.md) maps Linux accounts to Administrator and Viewer. An Operator between them, with scrubs and snapshots, waits for somebody who needs it.
- The helper enforces the configured grants as the maximum for the whole service, independent of the role. It never exceeds them, even if `serve` is compromised.
- `serve` sends the name of the person with each write for the audit record. Only administrators write, so the role is not sent. The helper logs the name as claimed by `serve` and never uses it to widen access.
- File restore in the managed service requires the Administrator role and an explicit restore grant in the helper's configuration, `--restore`, off by default. The peer write check stays for the foreground helper.

## Alternatives

- The helper verifies the password at sign-in, but not who sends a later write. A token from that sign-in with each write would let it, and needs a store of sessions in the helper. Reconsider it if a deployment must resist a compromised web process per user, not per service.
- One helper per role still depends on `serve` to choose the right socket.

## Consequences

A compromised `serve` can use every grant given to the service. With `--restore` that includes putting an old file with its former owner and mode next to the original, anywhere in the granted datasets, for example an `authorized_keys2` that was removed. The [threat model](../THREAT-MODEL.md) says what each grant gives away; keep the default grants narrow. Tests must cover each role against each operation in `serve`, and direct socket requests outside the grants. Operators who want the stricter boundary keep the foreground deployment.
