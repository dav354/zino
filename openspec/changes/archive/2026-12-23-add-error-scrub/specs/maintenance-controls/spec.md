## ADDED Requirements

### Requirement: Scrub of damaged files

The explorer SHALL offer a scrub of only the blocks with known errors when a pool lists data errors and no scrub or resilver runs or is paused, through the same reviewed plan as other maintenance.

#### Scenario: Pool with data errors

- **WHEN** an operator opens the page of a pool that lists data errors, chooses **Scrub damaged files**, reviews and applies it
- **THEN** the page names the data errors, the preview names `zpool scrub -e` and says where its progress appears, and the native error scrub runs

#### Scenario: Nothing to check

- **WHEN** the pool lists no data errors, or another scan runs or is paused
- **THEN** the page does not offer it, and a direct request is refused without running anything
