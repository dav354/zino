# 0019. Read monitoring data as the local CLI user

**Status:** Accepted

## Context

An operator connected over SSH should be able to check storage while `serve` is stopped. The foreground [PAM session](0013-foreground-login.md) authenticates HTTP clients to one account, not local processes.

## Decision

Run `status`, `tasks`, `tasks follow` and `support` under the invoking non-root Linux account. Where root is the only person, `support` names the command that runs it as the account of the service, which may read the journal. Share the explorer's fixed read queries, parsers, task identity and read-only rules in process. Native permissions belong to the caller. Never borrow the web process's session or groups. No listener, helper or fallback to another identity.

## Alternatives

An HTTP client could share server samples, but would need a running server, a login flow and credential handling. A local socket would require a service and peer authorization. Shelling out to a second copy of the binary would duplicate process management.

## Consequences

Each follow process samples independently. Two accounts can see different results, especially for journal access. Compare readings taken under the same identity and at the same native state. Remote automation and a stable machine interface remain separate work.
