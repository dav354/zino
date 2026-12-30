## ADDED Requirements

### Requirement: Report from a broken installation

`zino support` SHALL print its report without `serve` and without the helper, and SHALL change nothing. A reading that fails or takes too long SHALL appear with its reason and SHALL NOT stop the others.

#### Scenario: Helper does not start

- **WHEN** a wrong option keeps the helper from starting
- **THEN** the report shows the state of its unit, its options and its last lines in the journal

#### Scenario: ZFS module not loaded

- **WHEN** no ZFS command answers
- **THEN** the report says so and still has the versions, units and journal lines

#### Scenario: Account without rights

- **WHEN** an account that may not read the journal runs the command
- **THEN** the report names what is missing and how to get it, and has everything else

#### Scenario: Hanging pool

- **WHEN** a pool does not answer
- **THEN** the report ends within a minute and names the reading that timed out

### Requirement: Names replaced by default

The report SHALL replace the names of pools, datasets, snapshots, shares, accounts, groups and the host, and serial numbers, GUIDs, addresses and mountpoints, each by the same placeholder everywhere. The words `zino`, `zfs`, `zpool`, `root` and `nobody` SHALL stay, because they say nothing about a host. It SHALL never contain a password, a hash, a key or a token, also not with `--names`.

#### Scenario: Same thing twice

- **WHEN** a dataset appears in an error and in a journal line
- **THEN** both show the same placeholder

#### Scenario: Name inside a word

- **WHEN** a pool is called `a`
- **THEN** only that name is replaced, not the letter in other words

#### Scenario: Unknown name

- **WHEN** a journal line names a dataset that no longer exists
- **THEN** everything in the form of a path or dataset name in that line is replaced as well

#### Scenario: Nothing hidden from the operator

- **WHEN** the report ends
- **THEN** it says on standard error that journal lines are free text and should be read before sharing
