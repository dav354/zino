# oidc-sign-in Specification

## Purpose

How people sign in to the installed service through an identity provider.

## Requirements

### Requirement: Mapped identities

Zino SHALL open a session only for an identity whose issuer, audience, signature, nonce and expiry are valid and whose groups map to a role.

#### Scenario: No mapped group

- **WHEN** an identity without a mapped group signs in
- **THEN** no session exists and the page says that the account has no access

#### Scenario: Same address

- **WHEN** another identity has the e-mail address of an administrator
- **THEN** it gets no role from that

#### Scenario: Altered response

- **WHEN** state, nonce, issuer or verifier do not match
- **THEN** the sign-in fails and the log names the kind of fault, not the token

### Requirement: Outage of the provider

Without the provider nobody SHALL be let in by another way that is not configured.

#### Scenario: Provider down

- **WHEN** only OIDC is configured and the provider does not answer
- **THEN** nobody can sign in, and the page says so and how root lets Linux accounts in

#### Scenario: Linux accounts beside the provider

- **WHEN** the provider does not answer and Linux accounts are not excluded
- **THEN** they sign in as before

#### Scenario: Linux accounts again

- **WHEN** root sets `linux_accounts = true` and restarts the service while the provider is down
- **THEN** Linux accounts sign in

### Requirement: Mistakes in the settings

A mistake in the file of the host SHALL never let in more people than the file without the mistake.

#### Scenario: Restriction in the wrong place

- **WHEN** `linux_accounts` stands anywhere except directly in `[sign_in]`
- **THEN** Linux accounts cannot sign in, and the log names the line

#### Scenario: Comment

- **WHEN** the key only appears in a comment of a valid file
- **THEN** it changes nothing

### Requirement: Installed service only

Only the installed service SHALL offer providers.

#### Scenario: Run by hand

- **WHEN** somebody starts `serve` in a terminal on a host with providers
- **THEN** only the password of their own account signs in

### Requirement: Changes by an OIDC identity

The history SHALL name issuer and subject of the person, and an identity SHALL never count as the Linux account of the same name.

#### Scenario: Same name

- **WHEN** the identity `alice` saves settings while a Linux account `alice` exists
- **THEN** the file of the Linux account does not change

### Requirement: Settings without a Linux account

Zino SHALL keep the settings of a person from a provider by issuer and subject, in its own state directory, and SHALL take neither a role nor a group from them.

#### Scenario: New name

- **WHEN** the name and the e-mail address of a person change at the provider
- **THEN** their settings still count, and another person with the former name does not get them

#### Scenario: Two providers

- **WHEN** two providers have a person with the same subject
- **THEN** each has settings of their own

#### Scenario: No place left

- **WHEN** the limit of files is reached and another person signs in
- **THEN** the defaults of the host count and the page says why nothing can be saved
