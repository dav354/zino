## ADDED Requirements

### Requirement: Delivery

Zino SHALL send a notification for each beginning and end in the history that a rule selects, and SHALL repeat a failed delivery up to four times.

#### Scenario: Degraded pool

- **WHEN** a pool loses a disk and a rule sends errors to a webhook
- **THEN** the webhook gets one request with pool, severity, time and text

#### Scenario: Recovery

- **WHEN** the pool is healthy again
- **THEN** the same target gets the end

#### Scenario: Target down

- **WHEN** a target does not answer for ten minutes
- **THEN** the message arrives after a repeat, and the history shows no second problem

#### Scenario: Target stays down

- **WHEN** every repeat fails
- **THEN** the page shows the failed delivery apart from the problem

### Requirement: Fewer messages

A rule SHALL be able to limit how often it repeats and to stay silent in given times. Errors SHALL pass quiet hours unless the rule says otherwise.

#### Scenario: Flapping mount

- **WHEN** a problem begins and ends ten times within the pause of the rule
- **THEN** the target gets one message that says so

#### Scenario: Maintenance window

- **WHEN** a window covers the pool
- **THEN** nothing is sent, the history is complete, and what still lasts at its end is sent then

### Requirement: Muted warnings

A [muted](../../../track-problems/specs/known-pools/spec.md) warning SHALL send no notification, neither for its beginning nor for its end. A worse one is another warning and SHALL be sent.

#### Scenario: Muted

- **WHEN** a muted problem goes away and comes back before the end of the time
- **THEN** the history records both and nothing is sent

#### Scenario: Worse than before

- **WHEN** a pool with a muted warning about one failed disk loses another
- **THEN** each target whose rule selects it gets the new problem

### Requirement: Secrets of targets

A secret SHALL come only from a systemd credential and SHALL appear in no page, log, error text or command line.

#### Scenario: Credential missing

- **WHEN** a target names a credential that does not exist
- **THEN** the target shows as unavailable with the name of the credential, and the others work

#### Scenario: Failed request

- **WHEN** a webhook with a secret in its address refuses the request
- **THEN** the error names the target, not the address

### Requirement: Check before use

Zino SHALL check targets, rules and templates when it reads them and SHALL offer a test and a preview.

#### Scenario: Unknown field

- **WHEN** a template names a field that does not exist
- **THEN** the page names the template and the line, and the built-in text is sent instead

#### Scenario: Test

- **WHEN** an administrator tests a target
- **THEN** it gets a message marked as a test, and the page shows the answer

### Requirement: Heartbeat

With a heartbeat address set, Zino SHALL call it after each complete look and SHALL NOT call it otherwise.

#### Scenario: Service hangs

- **WHEN** a look does not end
- **THEN** the address is not called
