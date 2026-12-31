## ADDED Requirements

### Requirement: Several dataset grants

The helper SHALL accept `--datasets` more than once. A dataset that is missing SHALL hold up neither the other grants nor the sign-in.

#### Scenario: Two pools

- **WHEN** the helper starts with `--datasets tank --datasets backup/media`
- **THEN** it accepts changes in both and refuses `backup/other`

#### Scenario: One of them is missing

- **WHEN** one named dataset does not exist
- **THEN** the helper names it, serves everything else, and accepts changes there once it exists, without a restart

### Requirement: Changes to the running system carry a warning

The helper SHALL NOT refuse a grant or an operation because it contains the running system. The review of a change to the filesystem mounted at `/`, to one above it or to one below it SHALL say so.

#### Scenario: System dataset

- **WHEN** a host runs from `rpool/ROOT/pve-1`, the grant names `rpool`, and an administrator reviews a rollback or a property of `rpool/ROOT/pve-1` or `rpool/ROOT`
- **THEN** the review warns that the host runs from `rpool/ROOT/pve-1`, and the change can be applied

#### Scenario: Data beside the system

- **WHEN** the change concerns `rpool/data` on the same host, or `/` is not on ZFS
- **THEN** the review has no such warning

### Requirement: Restore a file through the service

A helper of the service SHALL restore a single file only if root started it with `--restore`, and then without asking whether the service account could write the target. Every other check of a restore SHALL stay. A helper for a person SHALL keep restoring only where that person could write, and SHALL NOT start with `--restore`.

#### Scenario: Without the grant

- **WHEN** an administrator reviews the restore of a file and the helper runs without `--restore`
- **THEN** no plan is made, and the page names the option and the file it belongs in

#### Scenario: With the grant

- **WHEN** the same helper runs with `--restore` and the target directory belongs to root
- **THEN** the verified copy appears there with its former owner and mode

#### Scenario: Foreground helper

- **WHEN** root adds `--restore` to a helper for an account with a login shell
- **THEN** it does not start

### Requirement: Verify a sign-in

A helper that root started with `--user NAME` for an account without a login shell SHALL verify the password of a Linux account through PAM and answer only with a refusal or with the name and role of the account. Every other helper SHALL refuse the request.

#### Scenario: Roles

- **WHEN** `root`, a member of `sudo` or a member of `zino-viewer` gives the right password
- **THEN** the answer names an administrator for the first two and a viewer for the third, by the groups at that moment

#### Scenario: No login shell

- **WHEN** a member of `sudo` with the shell `nologin` or `false` gives the right password
- **THEN** it is refused, unless the account is also in `zino-viewer`, which makes it a viewer

#### Scenario: Refusals look alike

- **WHEN** the password is wrong, the account is unknown, locked, expired or without a role, or it is the service account
- **THEN** each gets the same answer after the same two seconds

#### Scenario: Many attempts

- **WHEN** a second attempt arrives while one is checked
- **THEN** it is refused as busy at once, storage requests are still answered, and after the last attempt the next one is accepted without a lockout

#### Scenario: Secrets

- **WHEN** an attempt is logged
- **THEN** the entry holds neither the password nor a name that is no account of this host

#### Scenario: Malformed attempt

- **WHEN** the name or the password is empty, too long or contains a NUL byte
- **THEN** the request is refused without calling PAM

### Requirement: The journal names the person

`serve` SHALL send the name of the signed-in person with each change. The helper SHALL log it as claimed and SHALL NOT decide anything by it.

#### Scenario: Two administrators

- **WHEN** `alice` and `bob` each change a dataset through the service
- **THEN** the journal of the helper and the task list name the right one for each change

## MODIFIED Requirements

### Requirement: Helper for the invoking account only

`zino helper` SHALL serve one account over a local socket: the one that invoked it through `sudo`, or the one that root names with `--user NAME`. It SHALL run in the foreground or as a systemd service, keep no state outside `/run` and refuse to serve root.

#### Scenario: Started through sudo

- **WHEN** `alice` runs `sudo zino helper`
- **THEN** a socket reachable only by `alice` appears, a request from `alice`'s `serve` is answered and the socket disappears when the helper stops

#### Scenario: Wrong peer or no sudo

- **WHEN** another account connects to the socket, root starts the helper without sudo and without `--user`, or the account is root or unknown
- **THEN** the connection is refused or the helper does not start, and no command runs

#### Scenario: Helper missing

- **WHEN** a signed-in operator requests a maintenance preview without a running helper
- **THEN** the preview explains how to start one, no write is attempted and inventory and tasks still load

#### Scenario: Host without sudo

- **WHEN** root runs `zino helper --user alice`
- **THEN** the helper serves only `alice` and ignores `SUDO_UID`

#### Scenario: Existing sudo rule

- **WHEN** a sudoers rule allows only `zino helper` and the caller adds `--user`
- **THEN** `sudo` refuses the command
