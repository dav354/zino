## ADDED Requirements

### Requirement: RAIDZ expansion as a task

The explorer SHALL show a RAIDZ expansion reported by native status as a task of its own, next to a scrub or resilver of the same pool, and SHALL offer no control for it.

#### Scenario: Running expansion

- **WHEN** a disk was attached to a RAIDZ VDEV and the expansion runs
- **THEN** the panel, the API and `zfsui tasks` show it with the bytes moved and to move

#### Scenario: Finished expansion

- **WHEN** native status reports the expansion as finished with fewer bytes moved than first estimated
- **THEN** the task is completed and shows no missing remainder

#### Scenario: Waiting for a resilver

- **WHEN** native status says that the expansion waits for a resilver
- **THEN** the task is paused
