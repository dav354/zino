# explorer-access Specification

## Purpose

Who may read live inventory, tasks and history or apply a reviewed plan, and how the foreground explorer starts.

## Requirements

### Requirement: Foreground operation with existing accounts

The manual explorer SHALL use a local-only listener, require successful PAM authentication, account checks and authorization for real inventory, and run without provisioning users, groups, services, credential sources or host configuration.

#### Scenario: Existing authorized Linux user

- **WHEN** an authorized existing user starts the foreground explorer and passes the login checks
- **THEN** the user can read permitted inventory without a new account, service installation or separate web password

#### Scenario: Rejected or unavailable login

- **WHEN** PAM is unavailable, the account is locked, credentials are wrong or the authenticated user is not authorized
- **THEN** host data remains inaccessible, no fallback account is created and diagnostics contain no credentials

#### Scenario: Wrong user name

- **WHEN** someone signs in with another user name and any password
- **THEN** the answer and its delay are those of a wrong password, and no page names the account before a sign-in

#### Scenario: Expired or missing session

- **WHEN** a browser or API client requests real inventory without a valid session, after expiry or after logout
- **THEN** the request returns no host inventory or sensitive details

### Requirement: Startup options

The executable SHALL distinguish the listener mode `serve` from the local commands `status`, `tasks`, `tasks follow` and `plan` and from `helper [--read-only | --datasets DATASET]`. `serve` SHALL bind only to `127.0.0.1`, use port 8080 by default and accept a single `--port` with a decimal value from 1 to 65535. Local commands and the helper SHALL NOT open a TCP listener or accept listener options. Only the service SHALL read [who may sign in](../oidc-sign-in/spec.md).

#### Scenario: Explicit port

- **WHEN** an unprivileged user starts `zino serve --port 18082`
- **THEN** the login page is available on `127.0.0.1:18082` only

#### Scenario: Invalid mode or options

- **WHEN** the command is missing, the options conflict, or a port is invalid or repeated
- **THEN** startup fails before creating a listener and never falls back to another mode

#### Scenario: Mixed command forms

- **WHEN** the caller runs `tasks --port 8080`, `status --read-only`, `tasks follow extra`, `helper --port 8080` or `plan --port 8080`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts

#### Scenario: Invalid dataset grant syntax

- **WHEN** `--datasets` is missing its argument, repeated, combined with `--read-only` or supplied outside `helper`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts

### Requirement: Writes refused below the browser

The explorer SHALL reject storage and host mutations at every reachable backend boundary, except allowlisted maintenance and scoped dataset operations that a signed-in session applies through a reviewed plan in `serve` without `--read-only` and that a running helper accepts.

#### Scenario: Direct write request

- **WHEN** an authenticated client attempts a property change or a feature upgrade without a reviewed plan, any operation outside the allowlist, or any write in read-only mode
- **THEN** the operation is rejected without dispatching a mutating command or privileged write request

#### Scenario: Invalid native target

- **WHEN** a request supplies a target that could be interpreted as a command option or refers outside the allowed inventory
- **THEN** the backend rejects it before invoking any host command for that target

#### Scenario: Cross-origin or anonymous write

- **WHEN** a write request lacks a valid session or comes from another origin
- **THEN** it is rejected before a plan is built or the helper is contacted

#### Scenario: Read-only dataset pages

- **WHEN** the operator opens a dataset page in `serve --read-only` or posts a dataset change there
- **THEN** the page shows its actions as unavailable, direct posts are refused and the helper is not contacted

### Requirement: Session-bound event stream

Task, history and event routes SHALL require the same session as live inventory. An open stream SHALL NOT count as session activity; only a keepalive from a visible page SHALL.

#### Scenario: Stream without a session

- **WHEN** a client opens the task list, history or event stream without a valid session
- **THEN** it receives no task, history or host details

#### Scenario: Session ends during a stream

- **WHEN** the user signs out or the session expires while a stream is open
- **THEN** the stream ends and does not resume without a new login

#### Scenario: Visible and hidden panels

- **WHEN** one page with the task panel stays visible and another in a separate session stays hidden for longer than the idle timeout
- **THEN** the visible page keeps its session until the absolute limit and the hidden page's session expires

### Requirement: One sign-in check at a time

`serve` SHALL verify at most one password at a time. Another sign-in SHALL wait at most ten seconds for its turn, and no sign-in SHALL wait longer than 30 seconds for PAM.

#### Scenario: Concurrent sign-in attempts

- **WHEN** a second sign-in request arrives while PAM checks another
- **THEN** no second PAM transaction starts, and the second sign-in is refused with status 429 if the first check takes longer than ten seconds

#### Scenario: PAM does not answer

- **WHEN** a PAM module has not answered after 30 seconds
- **THEN** the sign-in ends with status 503 and without a session, and a later one is checked once the module has returned

### Requirement: Typed confirmation for destructive plans

The explorer SHALL issue a plan for an irreversible operation only with a confirmation the operator typed after reviewing it, matching the exact target name, and SHALL bind that confirmation to the single plan.

#### Scenario: Wrong or missing confirmation

- **WHEN** the typed name differs from the target in any character, or is missing
- **THEN** nothing runs and the preview is shown again without the typed text

#### Scenario: Stale destructive plan

- **WHEN** the target or its dependents change after confirmation
- **THEN** nothing runs, and a fresh review requires typing the name again
