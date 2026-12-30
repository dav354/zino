## ADDED Requirements

### Requirement: Advice for a share without a dataset

When no dataset belongs at the path of a share of Zino, the page SHALL name a missing pool as a possible cause. It SHALL suggest to remove the share only for a dataset that is gone for good.

#### Scenario: Pool not imported

- **WHEN** the pool of a shared dataset is missing after a restart
- **THEN** the advice names that pool and says to import it, if the share belongs to it

#### Scenario: Dataset destroyed over SSH

- **WHEN** every known pool is imported and the dataset is gone
- **THEN** the advice is to import its pool if that is missing, and to remove the share if the dataset is gone for good
