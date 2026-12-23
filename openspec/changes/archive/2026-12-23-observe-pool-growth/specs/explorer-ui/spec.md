## ADDED Requirements

### Requirement: Checkpoints and data errors stand out

The explorer SHALL name a pool checkpoint and data errors on the page of the pool and among the problems of the dashboard.

#### Scenario: Existing checkpoint

- **WHEN** a pool has a checkpoint
- **THEN** both pages say since when it exists, how much space it holds and that it blocks changes to the devices

#### Scenario: Healthy pool with damaged files

- **WHEN** a pool is `ONLINE` and lists data errors
- **THEN** the dashboard names the pool as a problem
