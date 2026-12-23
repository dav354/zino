# guest-lab Specification

## Purpose

How storage tests run in disposable virtual machines and when their reports count.

## Requirements

### Requirement: Disposable guests

The lab SHALL run storage tests only in a disposable virtual machine with disks it created itself, and guest code SHALL refuse to run anywhere else.

#### Scenario: Guest script on another machine

- **WHEN** a guest script starts on a host that lacks the lab's machine and disk serials
- **THEN** it exits before touching storage, accounts or services

### Requirement: Prepared image

The lab SHALL start each run from an unmodified prepared image and SHALL rebuild that image when the Debian image or the preparation changes.

#### Scenario: Second run

- **WHEN** a scenario runs again with an unchanged preparation
- **THEN** it installs no packages and starts from the same disk contents as the first run

#### Scenario: Interrupted preparation

- **WHEN** building the image fails or is interrupted
- **THEN** no later run uses the incomplete image

### Requirement: Strict report checks

The lab SHALL check live reports and saved fixtures with the same code and SHALL fail with the name of the check when an observation is missing, malformed or different.

#### Scenario: Missing refusal

- **WHEN** a report lacks a probe that must be refused
- **THEN** the check fails instead of treating the missing result as a refusal

#### Scenario: Skipped harness step

- **WHEN** the browser run finishes without naming every harness step
- **THEN** the run fails and names the unused steps

### Requirement: Secrets stay in the lab

The lab SHALL withhold a report or browser log that contains a generated password or key.

#### Scenario: Passphrase in a log

- **WHEN** a generated passphrase appears in a process log, the journal, pool history or the browser log
- **THEN** the run fails and does not print the affected output
