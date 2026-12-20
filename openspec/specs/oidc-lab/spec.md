# oidc-lab Specification

## Purpose

What the isolated delegated-login trial in `tests/oidc` must show. It is a test contract, not a supported authentication mode of zfsui.

## Requirements

### Requirement: Isolated delegated identity trial

The lab SHALL exercise delegated authentication against a local provider with ephemeral test identities and no route to real inventory or production sessions.

#### Scenario: Mapped viewer

- **WHEN** a test subject from the configured issuer completes the code flow with the mapped group
- **THEN** the client grants only the synthetic viewer scope and denies a write or journal request

#### Scenario: Missing mapping

- **WHEN** the group claim is absent or unmapped, even for an email shared with a mapped viewer
- **THEN** no viewer session is granted

#### Scenario: Invalid response

- **WHEN** the trial encounters a wrong issuer or audience, invalid signature, expired token, mismatched state or nonce, or an invalid PKCE verifier
- **THEN** the flow fails without creating a session or exposing credentials in diagnostics

#### Scenario: Expired local session

- **WHEN** a lab session expires or the test user signs out
- **THEN** its previous cookie no longer grants access to the synthetic view

#### Scenario: Provider outage and recovery

- **WHEN** the provider stops during login and later restarts
- **THEN** new logins fail closed during the outage, the lab records the fate of an existing session, no PAM fallback occurs and a fresh authorized login succeeds after recovery

#### Scenario: Lab teardown

- **WHEN** the trial succeeds or fails
- **THEN** temporary credentials and processes are removed, retained reports contain no secrets and the foreground and demo login boundaries remain unchanged
