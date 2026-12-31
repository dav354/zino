## ADDED Requirements

### Requirement: Entry of a change

The helper SHALL write one structured entry for each change with the person that `serve` named, the object and the result, and SHALL build it only from validated names.

#### Scenario: Refused change

- **WHEN** a grant is missing
- **THEN** the entry says that it was refused and why
