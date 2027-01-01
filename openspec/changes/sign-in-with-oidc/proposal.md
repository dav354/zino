# Sign in with OIDC

**Status: approved on 2026-12-30.** It builds on [ADR 0009](../../../docs/decisions/0009-oidc-authentication.md), which decides the library and the flow, and on the [trial with Keycloak](../../../tests/oidc/README.md).

## Why

Homelabs and offices with an identity provider want one sign-in with its second factor instead of one more use of the Linux password.

## What Changes

- **OIDC beside or instead of Linux accounts**, for one or more providers, with authorization code flow and PKCE.
- **Groups of the provider** become Administrator or Viewer. Whoever has neither is refused.
- **Recovery**: `zino auth recovery` on the host opens a sign-in for a limited time, with an entry in the history.
- **Test** of the settings before they count.

Not in this change: logout from the provider's side, SAML, trust in headers of a proxy, and a role between the two.

## Capabilities

### New Capabilities

- `oidc-sign-in`: [Sign-in, mapping, outage and recovery](specs/oidc-sign-in/spec.md).

## Impact

The first secret of the service, from a systemd credential. A client library: `openidconnect` failed the advisory check in the trial, so the first task compared them, and `jsonwebtoken` checks the signatures. Sessions last at most eight hours, because a withdrawal at the provider does not reach them. See the [tasks](tasks.md).
