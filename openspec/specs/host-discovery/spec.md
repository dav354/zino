# host-discovery Specification

## Purpose

How the explorer observes OpenZFS versions, command support and per-pool feature states without inferring one from another.

## Requirements

### Requirement: Independent version and capability observations

The explorer SHALL report OpenZFS userland and loaded module versions separately, preserve native version strings and evaluate the output contract of each required read command independently.

#### Scenario: Different installed and running versions

- **WHEN** the installed tools report a different release from the loaded module
- **THEN** both values and the discrepancy are visible without inferring support from version numbers alone

#### Scenario: Partial CLI support

- **WHEN** pool status returns valid JSON but the dataset property query rejects the JSON option
- **THEN** the pool result remains available and the dataset property capability is marked unsupported

#### Scenario: Missing access is not missing support

- **WHEN** the module version cannot be read or a probe is denied
- **THEN** the affected result reports unavailable or denied with a sanitized reason, not a fabricated version or a negative feature claim

### Requirement: Pool feature evidence

The explorer SHALL associate observed compatibility, read-only state and native feature properties with each imported pool independently. Discovery MUST NOT enable features, import pools or request upgrades.

#### Scenario: Two pools on one host

- **WHEN** the same feature is active on one pool and disabled on another
- **THEN** each pool shows its own state and neither state is applied host-wide

#### Scenario: Feature not yet active

- **WHEN** a pool reports an enabled but inactive feature, an unsupported feature reason or an unfamiliar state
- **THEN** the explorer preserves the distinction without treating missing or unknown information as disabled

#### Scenario: No imported pools

- **WHEN** host probes succeed and the imported pool list is empty
- **THEN** host observations remain available without invented per-pool feature states
