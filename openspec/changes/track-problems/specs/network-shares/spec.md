## ADDED Requirements

### Requirement: Advice for a share without a dataset

When no dataset belongs at the path of a share of Zino, the page SHALL name a missing pool as a possible cause. It SHALL suggest to remove the share only for a dataset that is gone for good.

#### Scenario: Pool not imported

- **WHEN** the pool of a shared dataset is missing after a restart
- **THEN** the advice is to import the pool, and no page tells the operator to remove the share

#### Scenario: Dataset destroyed over SSH

- **WHEN** every known pool is imported and the dataset is gone
- **THEN** the advice names both ways: bring the dataset back, or remove the share
