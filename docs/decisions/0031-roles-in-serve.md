# 0031. Enforce roles in serve, the maximum in the helper

**Status:** Accepted for the 0.5 managed service; amends [ADR 0025](0025-file-access-in-snapshots.md) and [ADR 0029](0029-helper-grant-set.md)

## Context

In the foreground deployment the helper's peer is the person who signed in. In the [managed service](../CLI.md#5-install-a-persistent-service) every request comes from the service account `zfsui`, whoever is using the browser. The helper then cannot tell a Viewer from an Administrator. ADR 0029 assumed its checks would stay the same, and ADR 0025 checks whether the peer could write the restore target. For the service account that answer is meaningless, and an OIDC user may have no Unix account at all.

## Decision

- `serve` maps the signed-in identity to Viewer, Operator or Administrator and authorizes every operation before it builds or applies a plan.
- The helper enforces the configured grants as the maximum for the whole service, independent of the role. It never exceeds them, even if `serve` is compromised.
- `serve` sends the identity and role with each write for the audit record. The helper logs them as claimed by `serve` and never uses them to widen access.
- File restore in the managed service requires the Administrator role and an explicit restore grant in the helper's configuration, off by default. The peer write check stays for the foreground helper.

## Alternatives

- Signed identity assertions from a separate authentication broker would let the helper verify the person. That adds a privileged component and key handling. Reconsider it if a deployment must resist a compromised web process per user, not per service.
- One helper per role still depends on `serve` to choose the right socket.

## Consequences

A compromised `serve` can use every grant given to the service. Document this in the threat model and keep the default grants narrow. Tests must cover each role against each operation in `serve`, and direct socket requests outside the grants. Operators who want the stricter boundary keep the foreground deployment.
