## ADDED Requirements

### Requirement: One sign-in check at a time

`serve` SHALL verify at most one password at a time and SHALL refuse a sign-in that arrives during another check instead of queueing it.

#### Scenario: Concurrent sign-in attempts

- **WHEN** a second sign-in request arrives while PAM checks another
- **THEN** it is refused at once with status 429, no second PAM transaction starts and the first attempt completes normally
