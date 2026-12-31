## ADDED Requirements

### Requirement: Draft of the NFS server settings

Zino SHALL collect changes to the settings of the NFS server in a draft apart from that of the shares, and apply all of them with one restart after one review.

#### Scenario: Threads and a version

- **WHEN** the operator changes the threads and turns a version off
- **THEN** one review shows both lines of the file and one restart, and the draft is empty after Apply

#### Scenario: The last version

- **WHEN** the draft turns off all versions but one, and the operator turns off that one too
- **THEN** it is refused at its field, and the draft keeps the others

#### Scenario: Shares change as well

- **WHEN** both drafts hold changes and both were reviewed
- **THEN** applying the shares leaves the settings in their draft, and these are applied only if they still do what their review said

#### Scenario: Changed after the review

- **WHEN** the server runs differently than at the review
- **THEN** nothing is applied, and the draft is shown for review again
