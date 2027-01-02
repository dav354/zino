## ADDED Requirements

### Requirement: Description of a dataset

Within a dataset grant, Zino SHALL set and remove the user property `zino:description` through a reviewed plan. It SHALL accept one line of up to 200 characters without control characters, and no other user property. The explorer SHALL show a description only at the dataset where it is set or was received.

#### Scenario: Written over SSH

- **WHEN** the operator sets the property with `zfs set` and refreshes
- **THEN** the page of the dataset, the list and the tree show it

#### Scenario: Child without its own

- **WHEN** `tank/data2` has a description and `tank/data2/raw` inherits the property
- **THEN** the page of `tank/data2/raw` shows none and offers to add one

#### Scenario: Removed

- **WHEN** the operator empties the field
- **THEN** the review shows `zfs inherit zino:description tank/data2`, and no local value is left

#### Scenario: Text as text

- **WHEN** the description holds quotes, `=`, `$(id)` or markup
- **THEN** ZFS stores exactly that text and every page shows it as text

#### Scenario: Unusual value from outside

- **WHEN** another tool stored several lines or 8 KiB
- **THEN** the page shows the shortened first line, and nothing changes until the operator saves
