# Local OIDC experiment

## Context

[The intended integration](../../../docs/INTEGRATIONS.md#authentication-and-credentials) maps issuer and subject to grants. The preview has no managed service identity, proxy trust or OIDC configuration. Its PAM cookie is `SameSite=Strict`.

## Goals / Non-Goals

Evaluate a real authorization round trip in isolation. Do not expose a path from test claims to live storage or relax the foreground cookie policy for callbacks.

## Decisions

- Review a pinned local provider, established client library and disposable environment before adding tooling. Confine provider and callback to the lab. Generate temporary test material during the run, disable sensitive browser artifacts and retain only sanitized outcomes. No production dependency or custom token verification.
- Exercise authorization code with PKCE, request binding via state and nonce, issuer, signature, audience and expiry validation. Test a read-only synthetic view with explicit group mapping. No group, no grant. No matching by email. A mapped viewer has no storage or journal authority.
- Compare an already-issued local session with a new login during an outage. Record the observed session and revocation window. Review policy for already authenticated users, callback cookies and local recovery separately before any managed deployment. Never fall back to PAM on provider failure.

## Risks / Trade-offs

Mocked claims alone cannot prove browser redirects or provider outage behavior. Distinguish provider-backed cases from negative fixtures. Keep ADR 0009 proposed until its scope and remaining recovery questions have been reviewed.
