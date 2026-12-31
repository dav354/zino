## ADDED Requirements

### Requirement: One package for the supported systems

Zino SHALL install on Debian 13, Ubuntu 26.04 and Proxmox VE 9 with one `apt install` of a downloaded package, without Nix, `sudo` or a build. It SHALL NOT install or replace storage packages.

#### Scenario: Fresh system

- **WHEN** root installs the package on a supported system
- **THEN** `zino --version` prints the version of the release, both services run and start again after a reboot

#### Scenario: Without Samba, NFS server or ZFS

- **WHEN** one of them is missing
- **THEN** the package installs all the same and `apt` proposes no storage package as a dependency

#### Scenario: Account name in use

- **WHEN** a person's account named `zino`, or one with a login shell, already exists
- **THEN** the installation stops before it changes anything and names the conflict

### Requirement: Closed until the operator opens it

A fresh installation SHALL listen on loopback only, let only `root`, members of `sudo` and members of `zino-viewer` sign in, and allow no change except scrub and TRIM. The account `zino` SHALL have no password.

#### Scenario: First sign-in

- **WHEN** `root` or a member of `sudo` signs in right after the installation
- **THEN** pools, datasets and the task history appear, without a new account or password

#### Scenario: Service account

- **WHEN** someone tries to sign in as `zino`
- **THEN** the attempt is refused like a wrong password

### Requirement: Grants in one file

The helper service SHALL take its grants from `HELPER_OPTIONS` in `/etc/default/zino`, which only root can write.

#### Scenario: Grant a dataset and its shares

- **WHEN** root sets `--datasets tank/media --shares` and restarts `zino-helper`
- **THEN** the interface can change and share `tank/media` and nothing beside it

#### Scenario: Name with a space

- **WHEN** the file names `"tank/my data"` in quotes
- **THEN** the grant covers exactly that dataset

#### Scenario: Wrong option

- **WHEN** the file contains an unknown option
- **THEN** the helper stays stopped with the reason in its status, an open session still shows the inventory, and nobody can sign in until the file is corrected

#### Scenario: Pool imported later

- **WHEN** a granted pool is not imported yet at boot
- **THEN** people can sign in at once, and changes there work after the import, without a restart of the helper

### Requirement: Updates keep settings and running work

An update or downgrade SHALL keep `/etc/default/zino` and all native files, and SHALL NOT interrupt native work.

#### Scenario: Update during a native write

- **WHEN** the package is updated while a native write runs
- **THEN** the write completes, both services run the new version, and further writes are refused as busy until it ends

#### Scenario: Update during a long copy

- **WHEN** the package is updated or removed while the helper copies the files of a dataset
- **THEN** `apt` stops with the reason, and the copy and the installed version keep running

#### Scenario: Downgrade

- **WHEN** root installs an older package that has these services
- **THEN** both start with the same settings, and at most the metric history is lost

#### Scenario: Port during an update

- **WHEN** another account tries to take the port while the package is updated
- **THEN** it never gets it

### Requirement: Removal leaves the storage as it is

Removing or purging the package SHALL NOT change pools, datasets, shares, Samba accounts, Linux accounts of people, timers or a native configuration file.

#### Scenario: Remove and reboot

- **WHEN** root removes the package and restarts the host
- **THEN** a second machine still reaches the SMB and NFS shares, and nothing of Zino runs

#### Scenario: Install again

- **WHEN** root installs the package again after removing it
- **THEN** settings and history are back

#### Scenario: Purge

- **WHEN** root purges the package
- **THEN** `/etc/default/zino` and `/var/lib/zino` are gone, the account `zino` remains without a password, and the shares still work

### Requirement: Change from a manual run

The package SHALL install on a host where Zino was started by hand before.

#### Scenario: Port still in use

- **WHEN** a manual `serve` holds the port during the installation
- **THEN** the package installs, the status of the socket names the conflict, and the socket starts once the port is free

#### Scenario: Shares from before

- **WHEN** the manual helper wrote shares and the service has the same grants
- **THEN** the interface shows them as Zino's own
