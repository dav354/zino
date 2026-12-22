# 0029. Authorize helper requests against a set of grants

**Status:** Accepted; roles in the managed service are amended by [ADR 0031](0031-roles-in-serve.md)

## Context

[ADR 0023](0023-dataset-write-scope.md) gave the helper one optional dataset grant. [ADR 0024](0024-pool-and-disk-grants.md) proposes repeatable `--pool` and `--disk` grants, and 0.5 plans Viewer, Operator and Administrator roles from configuration. Attaching each new grant kind to the existing single field would leave 0.5 with a second authorization model next to the helper's.

## Decision

The helper resolves its grants once at startup into one set and authorizes every request as operation × resource against that set. Today the set holds at most one dataset grant from `--datasets`; scrub and TRIM need no named grant. A request names the grant it was planned under. The helper refuses it unless that exact grant, with its name and GUIDs, is in the set and every resource the request touches lies inside it. The scope answer lists all grants, and `serve` chooses the narrowest one that covers the dataset.

Future grant kinds, such as pools and disks, join the same set. The 0.5 managed service fills the set from configuration instead of command-line flags, and the checks stay the same.

## Alternatives

- One optional field per grant kind is shorter today but scatters authorization across operations.
- Checking roles only in `serve` would trust the HTTP process, contrary to [ADR 0004](0004-privilege-separation.md).

## Consequences

`--datasets` still accepts one dataset. Accepting it more than once becomes a small change rather than a new model. Each operation declares which resources it touches so that one dispatcher can check them uniformly.
