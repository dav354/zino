# oidc-sign-in Specification

## Purpose

How people sign in to the installed service through an identity provider, and how root lets somebody in without one.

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
- **THEN** the page says so and names the command for recovery

#### Scenario: Provider on this storage

- **WHEN** the pool with the provider is not imported
- **THEN** recovery on the host still works

### Requirement: Recovery on the host

`zino auth recovery` SHALL need root on the host, SHALL end after the given time, at most an hour, and SHALL leave an entry in the history.

#### Scenario: Expired

- **WHEN** the time is over
- **THEN** the address and its sessions no longer work

#### Scenario: Over the network

- **WHEN** a request asks for recovery
- **THEN** there is no such operation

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
