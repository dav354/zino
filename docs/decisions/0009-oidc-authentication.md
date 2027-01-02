# 0009. Delegate interactive authentication

**Status:** Accepted; Linux accounts are decided in [ADR 0049](0049-service-account-and-grants.md), OIDC is used by [Sign in with OIDC](../../openspec/changes/sign-in-with-oidc/proposal.md)

## Context

An offline homelab and an office using centralized identities have different availability needs. Maintaining another password store, MFA service and recovery system would expand the security boundary.

## Decision

Start with existing Linux accounts via PAM. Separate the [deployment modes](../INSTALL.md): a foreground run needs no service account or mandatory group; explicit setup may select existing users or groups for a managed deployment. A non-login service user runs the daemon, never represents the person signing in. Keep SMB and NFS permissions separate. Add OIDC as an optional profile. Delegate MFA, passkeys, LDAP or Active Directory federation and account recovery to the chosen identity system. Map authenticated identities to local grants, deny unmapped users and separate API tokens from interactive sessions. In OIDC-only mode never fall back automatically to PAM. Linux accounts sign in beside a provider unless the file of the host excludes them, and root can change that on the host at any time.

### OIDC

- `serve` runs the flow itself: authorization code with PKCE `S256` for a confidential client. `jsonwebtoken` 12 with `rust_crypto` only checks the signature. Zino checks issuer, audience, `azp`, nonce and times, so that the log can name what is wrong.
- Each key of the provider gets one algorithm from its type and its own `alg`, never from the token. Shared secrets, `none` and RSA keys below 2048 bits are left out. An unknown key makes Zino read the keys again, at most once a minute; each key counts for an hour.
- Requests go through `/usr/bin/curl --config -` as for [notifications](0054-notifications.md): HTTPS only, ten seconds, 256 KiB, no redirects, the client secret on standard input.
- Only issuer and subject identify a person. In plans and logs they appear as `ISSUER#SUBJECT`, which cannot be the name of a Linux account because of its colon. Name and e-mail are only shown.
- State, nonce and PKCE verifier stay in `serve` for ten minutes and count once, together with a `SameSite=Lax` cookie in the browser that began. The session cookie stays `Strict`, so the way back ends on a page that opens `/` itself.
- Every provider has its own callback address, and an `iss` in the answer has to fit (RFC 9207).
- The settings stand in `/etc/zino/config.toml` ([ADR 0052](0052-configuration-files.md)) and are read at the start. A mistake in them never opens another way in: a wrong value for `linux_accounts` counts as `false`, as does this key in any other place, and if the file is no TOML but names these settings, nobody can sign in.
- A session lasts at most eight hours, because a withdrawal at the provider does not reach it.

## Alternatives

### Client library

Added packages are counted against the 84 in `Cargo.lock` before the change. None has an open advisory.

| Choice                               | More packages | Twice in the tree | Against it                                       |
| ------------------------------------ | ------------- | ----------------- | ------------------------------------------------ |
| `jsonwebtoken` 12 with `rust_crypto` | 55            | 1, while building | The flow around the signature is ours to test    |
| `jsonwebtoken` 12 with `aws-lc-rs`   | 23            | none              | C code and three more licences                   |
| `openidconnect` 4.1.1                | about 94      | 9                 | Largest tree, with an HTTP client                |
| `ring` alone                         | 16            | none              | Parsing and checking the token would be ours too |

### Sign-in

Built-in accounts, TOTP and password resets duplicate an identity provider. Trusting arbitrary proxy headers can allow impersonation. OIDC as the only deployment option would make an independent offline installation harder.

A code that root creates on the host for the time of an outage would be a second way in for what `linux_accounts = true` and a restart already do.

## Consequences

Verify foreground login and service-mode PAM constraints independently. Do not grant the web process access to password hashes. If safe verification is unavailable, deny access. Review token validation, sessions, CSRF, trusted proxies, and outage behavior. Keep credential material out of Git and logs. A successful login never bypasses read-only or resource policy.

The [lab with Keycloak and Authelia](../../tests/oidc/README.md) supports the mapping rules: issuer, subject and an explicit group granted access, the same email without the group did not, and seven injected token and binding faults were rejected. An outage of the provider blocked new sign-ins without any fallback.

- Groups reach Zino only if the provider puts them into the ID token. Denial stays the default.
- `serve` opens connections, so a host with OIDC loosens the sandbox of its unit in the same drop-in that hands over the client secret. Without OIDC the unit stays closed.
- Refresh tokens and a logout from the provider's side are left out.
- `syn` 2 is built beside `syn` 3 for two macros, which `deny.toml` allows for exactly that version.
