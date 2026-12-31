## ADDED Requirements

### Requirement: Self-test on demand

With the grant for schedules, the page of a disk SHALL start a short or a long self-test and SHALL show its progress and result.

#### Scenario: Test running

- **WHEN** a test already runs
- **THEN** the page shows it and offers to stop it

#### Scenario: Not supported

- **WHEN** the disk cannot test itself
- **THEN** the page says so and offers nothing

### Requirement: Protection against power loss

The page SHALL say of ECC memory and of the power-loss protection of an SSD what the hardware reports, or that it does not report it.

#### Scenario: Unknown drive

- **WHEN** an SSD reports nothing about it
- **THEN** the page says “not reported” and not “no”
