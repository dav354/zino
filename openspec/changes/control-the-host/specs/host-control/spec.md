## ADDED Requirements

### Requirement: Services

The Host page SHALL show the services that storage and sharing need, and SHALL offer their control only with the grant.

#### Scenario: Restart Samba

- **WHEN** an administrator restarts `smbd` while clients are connected
- **THEN** the review names their number and the result shows the state that systemd reports

#### Scenario: Service fails

- **WHEN** the service does not start again
- **THEN** the result shows the last lines of its log

#### Scenario: Not installed

- **WHEN** a host has no Samba
- **THEN** the page does not list it as failed

### Requirement: Review of a restart

The explorer SHALL show, without a grant and without changing anything, what a restart or a shutdown ends and what will not come back by itself, including running scrubs, resilvers and self-tests, connected clients and saved values that begin to count. Each line SHALL be marked as certain, expected or unknown and SHALL link to its page. A reading that fails SHALL appear as unknown.

#### Scenario: Locked after the start

- **WHEN** a dataset with a passphrase is unlocked and shared over SMB
- **THEN** the review names the dataset and the share as not available until somebody loads the key

#### Scenario: Pool without automatic import

- **WHEN** a pool has `cachefile=none`, or no unit that imports pools is enabled
- **THEN** the review names the pool and the reason

#### Scenario: Kernel without ZFS

- **WHEN** an installed kernel has no ZFS module
- **THEN** the review names that kernel and says that no pool is available if it starts

#### Scenario: Running but not enabled

- **WHEN** the NFS server runs and is not enabled
- **THEN** the review names it with the exports that end

#### Scenario: Resilver runs

- **WHEN** a pool resilvers
- **THEN** the review warns that it starts again from the beginning and that redundancy is reduced until then

#### Scenario: Nothing to lose

- **WHEN** every reading succeeds and nothing is lost
- **THEN** the review says in one sentence what is expected back, without calling it certain

### Requirement: Restart and shutdown

With the grant `--power`, an administrator SHALL be able to restart or shut down the host after the review and the typed name of the host. Zino SHALL NOT force it.

#### Scenario: Copy in progress

- **WHEN** Zino rewrites the files of a dataset
- **THEN** the page names the job and offers no restart until it has ended

#### Scenario: Native write running

- **WHEN** a write of ZFS holds the lock
- **THEN** the request is refused as busy

#### Scenario: Changed since the review

- **WHEN** a finding that loses something appears between review and confirmation
- **THEN** nothing restarts and a new review names it

#### Scenario: Restarted

- **WHEN** the operator confirms
- **THEN** the page says that the connection ends, asks nobody to press again and shows the sign-in once the host answers

#### Scenario: Not granted

- **WHEN** the helper has no `--power` or does not run
- **THEN** the review stays complete and ends with the native command

### Requirement: Clock and name

Zino SHALL set the time zone, the synchronization and the host name through the tools of systemd and SHALL compare the result.

#### Scenario: No synchronization

- **WHEN** no time service is active
- **THEN** the page shows it as something that needs attention

#### Scenario: New name

- **WHEN** the host gets another name
- **THEN** the review lists addresses of shares and the external address of Zino that contain the old one

### Requirement: Network

The Host page SHALL show the network without offering a change.

#### Scenario: Unknown backend

- **WHEN** the configuring program is not recognized
- **THEN** the page says so and still shows addresses

### Requirement: Logs

Administrators SHALL see the log of the listed services, up to 500 lines, as text.

#### Scenario: Viewer

- **WHEN** a viewer opens the page
- **THEN** no log is offered or answered
