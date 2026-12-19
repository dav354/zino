## ADDED Requirements

### Requirement: Separate smoke and trusted guest checks

The workflow SHALL run ordinary smoke checks without privileged lab access and reserve guest execution for approved code on isolated KVM infrastructure.

#### Scenario: Ordinary change

- **WHEN** a pull request or push runs the smoke workflow
- **THEN** formatting, Clippy, locked workspace tests and fixture checks run and a failure in any check fails the job

#### Scenario: Untrusted revision

- **WHEN** an unapproved branch or fork proposes a workflow change
- **THEN** it cannot schedule work on the trusted guest runner, access its workspace or supply artifacts to a privileged job

#### Scenario: Approved guest run

- **WHEN** the approved revision runs on an isolated KVM runner
- **THEN** the guest smoke uses disposable disks, verifies guest and browser results, discards the workspace and retains no credentials

#### Scenario: Unavailable guest evidence

- **WHEN** KVM is unavailable, the run times out or the guest report is incomplete
- **THEN** the guest result is blocked or failed independently of a successful ordinary smoke check
