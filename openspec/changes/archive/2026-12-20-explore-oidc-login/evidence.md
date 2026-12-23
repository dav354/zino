# OIDC trial evidence

## Checks

- `nix develop .#lab -c bash tests/oidc/run.sh` on x86_64 Linux with Keycloak 26.8.2 from the pinned nixpkgs: 11 Chromium cases passed in about 1.1 minutes. No generated credential or JWT appeared in the retained Playwright and client output. The run removed its directory and processes.
- The first full run passed all cases but exited 143 and left Keycloak and the directory behind: `set -e` stopped the cleanup trap at `wait` on the terminated client. The trap now disables `set -e` and fails if anything remains.
- Failure and interruption: a run with no matching test exited 1, and a run interrupted with SIGINT after Keycloak had started removed everything. One process count right after an earlier failing run showed a Keycloak process that I could not attribute; a repeat with a full process listing and an isolated start and stop of `provider.sh` showed none.
- `nix develop -c just check`: 146 Rust tests, Clippy, formatting, fixtures and strict OpenSpec validation passed; `nix develop .#lab -c playwright test --config tests/e2e/playwright.config.js`: 21 local demo tests passed. Zino's `Cargo.lock` is unchanged.
- In `tests/oidc-lab`, Clippy passed. `cargo deny check advisories bans sources` failed advisories, and `cargo audit` reported the same: RUSTSEC-2023-0071 (Marvin timing attack in `rsa` 0.9.10, which concerns private-key operations; the client only verifies signatures) and RUSTSEC-2026-0543 (`chrono` unmaintained). Both come from `openidconnect` 4.1. Bans and sources passed with duplicate-version warnings.

## Scenario map

All cases ran against a real provider through Chromium ([cases](../../../../tests/oidc/lab.spec.js), [client](../../../../tests/oidc/client/src/main.rs)). The faults are injected in the test-only client; the provider, the code exchange and the `openidconnect` verifier are real.

| Scenario                     | Evidence                                                                                                                                                                                                                                                                                                                         |
| ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Mapped viewer                | `a mapped viewer sees only the synthetic view`: `viewer` gets the synthetic text; `POST /api/write` and `GET /api/journal` return 403.                                                                                                                                                                                           |
| Missing mapping              | `users without the mapped group get no session`: `stranger` (same email as `viewer`, no group) and `outsider` (unmapped group) get 403 and no session cookie.                                                                                                                                                                    |
| Invalid response             | Seven `a wrong … creates no session` cases. The client log names the rejections: state mismatch, code exchange refused (PKCE), `InvalidNonce`, `InvalidAudience`, `InvalidIssuer`, `SignatureVerification`, `Expired`. Each page contains no JWT or password, and the same browser signs in correctly afterwards.                |
| Expired local session        | `logout and expiry end the local session`: a replayed cookie after logout redirects to `/login`; a fresh session redirects after 46 seconds.                                                                                                                                                                                     |
| Provider outage and recovery | `a provider outage fails closed and recovers`: stopping Keycloak during a login leaves no session, and a new login cannot start. A session issued before the outage still grants the view, because the client never consults the provider again. After a restart, a fresh login succeeds. The lab client has no PAM path at all. |
| Lab teardown                 | `run.sh` checks for leftovers on every exit; see Checks.                                                                                                                                                                                                                                                                         |

## Findings for a managed login

These answer the trial's questions; deciding them belongs to [ADR 0009](../../../../docs/decisions/0009-oidc-authentication.md) and a separate change.

- A local session outlives the provider until its own expiry. Revocation at the provider reaches Zino only at the next login unless Zino checks back or keeps sessions short.
- The callback is a top-level navigation from the provider. In the lab both share the site `127.0.0.1`; with a provider on another site, a `SameSite=Strict` binding cookie would not arrive. The lab uses `Lax` for the binding cookie only. The foreground session cookie is unchanged.
- Group mapping needs provider configuration (here a group-membership mapper into the ID token). Without it every user is denied, which is the safe default.
- Email addresses are not unique in this realm; mapping by issuer and subject plus group held.
- `openidconnect` 4.1 currently fails the advisory check through `rsa` and `chrono`. A production client needs a dependency decision with those advisories in view.

## Limits

Only Keycloak, Chromium and loopback HTTP were tested. TLS, a provider on another site, refresh tokens, back-channel logout, key rotation, a reverse proxy and local recovery were not.
