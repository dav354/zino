## ADDED Requirements

### Requirement: Module parameters need their own grant

The helper SHALL change module parameters only when it was started with `--module-parameters`. The option SHALL need no dataset grant and SHALL allow nothing else.

#### Scenario: Existing helper command

- **WHEN** the helper runs with `--datasets` and `--shares` only
- **THEN** it refuses every change of a parameter, and the page names the missing option

#### Scenario: Reviewed state is gone

- **WHEN** a running value, one of the files or the kernel command line differs from the review
- **THEN** the helper changes nothing

#### Scenario: Read-only helper

- **WHEN** the helper was started with `--read-only`
- **THEN** it refuses the change and the build
