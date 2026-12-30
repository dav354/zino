## ADDED Requirements

### Requirement: Error text of a failed write

After a failed native write the helper SHALL return at most the last 4 KiB of its error text without control characters, and SHALL return none for a command that reads a secret.

#### Scenario: Unforeseen refusal

- **WHEN** `zfs` refuses a change with a message that Zino does not know
- **THEN** the result quotes the message below its own text

#### Scenario: Helper killed

- **WHEN** the helper is killed while the command writes
- **THEN** the command runs to its end and no file is left

#### Scenario: Hostile text

- **WHEN** the message holds escape sequences or markup
- **THEN** the page shows it as plain text

#### Scenario: Passphrase

- **WHEN** loading a key fails
- **THEN** the result has no native text

#### Scenario: Very long text

- **WHEN** the command writes 10 MiB
- **THEN** the last 4 KiB are shown, marked as cut
