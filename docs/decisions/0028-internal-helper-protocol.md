# 0028. Keep the helper protocol internal and its responses typed

**Status:** Accepted

## Context

[ADR 0004](0004-privilege-separation.md) asks for a small versioned local protocol between `serve` and the helper. Each new operation added an optional field to the response (`observed`, `scope`, `created`, `rows`, `comparison`, `restore`), and the client checked by hand that exactly the expected one was set. Every dataset request repeated its grant. 0.7 plans stable local sockets for other tools, which could be read as including this protocol.

## Decision

- The helper protocol is internal. `serve` and the helper always come from the same build; a version mismatch is refused with a request to restart both. Other tools will get their own documented interface in 0.7, never this socket.
- A response carries `read_only`, an optional refusal `reason` and exactly one typed `payload`: none, observed pool state, granted scopes, created snapshots, property rows, a comparison, a restore review or a verified restore. A failed operation can still carry a payload, for example the rows read after a failed property change.
- A dataset request names the grant it was planned under once, next to the operation. A scope request names none.

## Alternatives

- Keeping optional fields avoids a protocol change but requires a consistency check for every new field.
- A separate request type per operation would make the socket dispatcher larger without adding checks.

## Consequences

The client validates only that the payload matches the operation. The protocol versions stay as they are, since old and new builds are never combined. Tests must check that a payload of the wrong kind is rejected.
