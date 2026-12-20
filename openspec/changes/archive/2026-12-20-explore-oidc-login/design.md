# Local OIDC experiment

## Context

[The intended integration](../../../../docs/INTEGRATIONS.md#authentication-and-credentials) maps issuer and subject to grants. The preview has no managed service identity, proxy trust or OIDC configuration. Its PAM cookie is `SameSite=Strict`.

## Goals / Non-Goals

Evaluate a real authorization round trip in isolation. Do not expose a path from test claims to live storage or relax the foreground cookie policy for callbacks.

## Decisions

- Review a pinned local provider, established client library and disposable environment before adding tooling. Confine provider and callback to the lab. Generate temporary test material during the run, disable sensitive browser artifacts and retain only sanitized outcomes. No production dependency or custom token verification.
- Exercise authorization code with PKCE, request binding via state and nonce, issuer, signature, audience and expiry validation. Test a read-only synthetic view with explicit group mapping. No group, no grant. No matching by email. A mapped viewer has no storage or journal authority.
- Compare an already-issued local session with a new login during an outage. Record the observed session and revocation window. Review policy for already authenticated users, callback cookies and local recovery separately before any managed deployment. Never fall back to PAM on provider failure.

## Reviewed choices

The maintainer approved task 1.1 with:

- **Provider:** Keycloak from the pinned nixpkgs, started per run in development mode with an in-memory database and a realm imported from the repository. Realm, clients, users and groups are synthetic; generated passwords and client secrets live only in the run's temporary directory.
- **Client:** a separate crate `tests/oidc-lab` with its own `Cargo.lock`, outside the zfsui workspace, using `openidconnect`. zfsui's lockfile and binary stay unchanged; `cargo deny` runs for the lab crate separately.
- **Location:** the developer laptop in the lab shell. Provider, client and browser bind to `127.0.0.1` on free ports; the run deletes its directory, stops every process on exit and keeps a report without secrets.

The lab client serves only a fixed synthetic view. Test-only fault switches inject a wrong state, nonce, PKCE verifier, audience, issuer, signature or clock so each rejection runs through the real verifier. They exist only in the lab crate.

## Risks / Trade-offs

Mocked claims alone cannot prove browser redirects or provider outage behavior. Distinguish provider-backed cases from negative fixtures. Keep ADR 0009 proposed until its scope and remaining recovery questions have been reviewed.
