# 0009. Delegate interactive authentication

**Status:** Proposed

## Context

An offline homelab and an office using centralized identities have different availability needs. Maintaining another password store, MFA service and recovery system would expand the security boundary.

## Decision

Start with existing Linux accounts via PAM. Separate the [deployment modes](../CLI.md): a foreground run needs no service account or mandatory group; explicit setup may select existing users or groups for a managed deployment. A non-login service user runs the daemon, never represents the person signing in. Keep SMB and NFS permissions separate. Add OIDC as an optional profile. Delegate MFA, passkeys, LDAP or Active Directory federation and account recovery to the chosen identity system. Map authenticated identities to local grants, deny unmapped users and separate API tokens from interactive sessions. In OIDC-only mode never fall back automatically to PAM. Design an audited, temporary recovery path from an authorized local console or SSH session.

## Alternatives

Built-in accounts, TOTP and password resets duplicate an identity provider. Trusting arbitrary proxy headers can allow impersonation. OIDC as the only deployment option would make an independent offline installation harder.

## Consequences

Verify foreground login and service-mode PAM constraints independently in Debian. If verifying other accounts needs additional privileges, evaluate a narrowly scoped authentication broker separately from storage access. Do not grant the web process access to password hashes. If safe verification is unavailable, deny access. Review token validation, sessions, CSRF, trusted proxies, outage behavior and local recovery. Keep credential material out of Git and logs. A successful login never bypasses read-only or resource policy.
