## ADDED Requirements

### Requirement: One sign-in check at a time

`serve` SHALL verify at most one password at a time. Another sign-in SHALL wait at most ten seconds for its turn, and no sign-in SHALL wait longer than 30 seconds for PAM.

#### Scenario: Concurrent sign-in attempts

- **WHEN** a second sign-in request arrives while PAM checks another
- **THEN** no second PAM transaction starts, and the second sign-in is refused with status 429 if the first check takes longer than ten seconds

#### Scenario: PAM does not answer

- **WHEN** a PAM module has not answered after 30 seconds
- **THEN** the sign-in ends with status 503 and without a session, and a later one is checked once the module has returned
