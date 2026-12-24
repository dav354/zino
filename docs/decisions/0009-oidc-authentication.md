# 0009. Delegate interactive authentication

**Status:** Proposed

## Context

An offline homelab and an office using centralized identities have different availability needs. Maintaining another password store, MFA service and recovery system would expand the security boundary.

## Decision

Start with existing Linux accounts via PAM. Separate the [deployment modes](../FEATURES.md#commands-and-installation): a foreground run needs no service account or mandatory group; explicit setup may select existing users or groups for a managed deployment. A non-login service user runs the daemon, never represents the person signing in. Keep SMB and NFS permissions separate. Add OIDC as an optional profile. Delegate MFA, passkeys, LDAP or Active Directory federation and account recovery to the chosen identity system. Map authenticated identities to local grants, deny unmapped users and separate API tokens from interactive sessions. In OIDC-only mode never fall back automatically to PAM. Design an audited, temporary recovery path from an authorized local console or SSH session.

## Alternatives

Built-in accounts, TOTP and password resets duplicate an identity provider. Trusting arbitrary proxy headers can allow impersonation. OIDC as the only deployment option would make an independent offline installation harder.

## Consequences

Verify foreground login and service-mode PAM constraints independently in Debian. If verifying other accounts needs additional privileges, evaluate a narrowly scoped authentication broker separately from storage access. Do not grant the web process access to password hashes. If safe verification is unavailable, deny access. Review token validation, sessions, CSRF, trusted proxies, outage behavior and local recovery. Keep credential material out of Git and logs. A successful login never bypasses read-only or resource policy.

The [isolated Keycloak trial](../../tests/oidc/README.md) (Keycloak 26.8, Chromium, loopback HTTP) supports the mapping rules: issuer, subject and an explicit group granted access, the same email without the group did not, and seven injected token and binding faults were rejected. A provider outage blocked new logins without any fallback. It also left questions that a managed deployment must answer before this decision is accepted:

- A local session outlives a revocation at the provider until it expires. Choose short sessions, a check back with the provider or both.
- The provider's redirect to the callback is a cross-site navigation when the provider runs elsewhere; the login binding cookie then needs `SameSite=Lax`, separate from the `Strict` session cookie.
- Groups reach Zino only if the provider puts them into the ID token. Document the mapper and keep denial as the default.
- `openidconnect` 4.1 fails the advisory check through `rsa` 0.9 and the unmaintained `chrono`. Decide the client library with that in view.
- TLS, a provider on another site, refresh tokens, back-channel logout, key rotation and local recovery were not tested.
