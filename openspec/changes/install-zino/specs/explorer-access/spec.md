## ADDED Requirements

### Requirement: Listener from systemd

`serve` SHALL use a listening socket that systemd passes to it and SHALL refuse one that is not on loopback or that comes together with `--port`. While the service restarts, no other program SHALL be able to take the port.

#### Scenario: Restart of the service

- **WHEN** the service restarts and another account tries to listen on its port
- **THEN** that attempt fails, and a browser request waits and is answered by Zino

#### Scenario: Address in the network

- **WHEN** the socket unit was changed to `0.0.0.0:8080`
- **THEN** `serve` stops with the reason and answers nobody

### Requirement: One external address

`serve --origin https://NAME` SHALL accept requests for exactly that address besides the local ones and mark its session cookie as secure there. It SHALL ignore forwarded headers.

#### Scenario: Through a reverse proxy

- **WHEN** a browser opens the external address and signs in
- **THEN** pages, live updates and changes work, and the cookie is never sent without HTTPS

#### Scenario: Other name

- **WHEN** a request names a host that is neither local nor the external address
- **THEN** it is refused before any page is built

#### Scenario: Address without HTTPS

- **WHEN** `--origin` names an `http://` address, a path or no host
- **THEN** startup fails before a listener is used

### Requirement: Sign-in to the service

A `serve` whose own account has no login shell SHALL let the helper verify each sign-in and give the session the role from its answer. A foreground `serve` SHALL keep verifying only its own account, without a helper.

#### Scenario: Helper missing

- **WHEN** the helper does not answer
- **THEN** nobody can sign in, the page says that sign-in is unavailable, and open sessions stay

#### Scenario: Many sign-ins at once

- **WHEN** more than four sign-ins wait for the one being checked
- **THEN** every further one hears at once that it is busy, its connection is closed, and signed-in people still get their pages

#### Scenario: Groups change during a session

- **WHEN** an administrator is removed from `sudo` while signed in
- **THEN** the open session keeps its role until it ends, and the next sign-in is refused

### Requirement: Viewers only look

`serve` SHALL refuse every route that plans or applies a change for a viewer, before it reads or asks anything, and SHALL show no control for one.

#### Scenario: Pages of a viewer

- **WHEN** a viewer opens pools, datasets, snapshots, shares, accounts and the task list
- **THEN** each shows the same state as for an administrator, without a button or form that changes anything

#### Scenario: Forged request

- **WHEN** a viewer sends any of these forms by hand
- **THEN** the answer is 403 and nothing reaches the helper

## MODIFIED Requirements

### Requirement: Startup options

The executable SHALL distinguish the listener mode `serve` from the local commands `status`, `tasks`, `tasks follow` and `plan` and from `helper`. Without a socket from systemd, `serve` SHALL bind only to `127.0.0.1`, use port 8080 by default and accept a single `--port` with a decimal value from 1 to 65535. Local commands and the helper SHALL NOT open a TCP listener or accept listener options. No mode SHALL read a configuration file.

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

- **WHEN** `--datasets` is missing its argument, names a dataset twice, is combined with `--read-only` or is supplied outside `helper`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts
