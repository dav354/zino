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

### Requirement: Power

A restart or a shutdown SHALL need a review that names running scrubs, resilvers and jobs, connected clients and saved values that begin to count.

#### Scenario: Copy in progress

- **WHEN** a dataset is being rewritten
- **THEN** the review names the job and what happens to it

#### Scenario: Native write running

- **WHEN** a write of ZFS holds the lock
- **THEN** the request is refused as busy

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
