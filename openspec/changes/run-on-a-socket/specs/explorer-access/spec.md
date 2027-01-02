## ADDED Requirements

### Requirement: Private socket by default

Run by hand without a port, `serve` SHALL listen only on a socket in the runtime directory of its account, and SHALL accept only that account and root.

#### Scenario: Another account

- **WHEN** another account tries to connect
- **THEN** it cannot

#### Scenario: Left over

- **WHEN** a killed `serve` left its socket behind
- **THEN** the next start replaces it

#### Scenario: Already running

- **WHEN** another `serve` of the account answers on it
- **THEN** the start fails and names that process

#### Scenario: No runtime directory

- **WHEN** `/run/user/UID` does not exist
- **THEN** the start fails and names `--port`

### Requirement: Tunnel

The printed SSH command SHALL lead to a page that works.

#### Scenario: Sign in through the tunnel

- **WHEN** the operator runs the printed command and opens the printed address
- **THEN** sign-in, live updates and changes work

#### Scenario: Any local port

- **WHEN** the tunnel starts at another port of the other computer
- **THEN** the page works there too, and a form from any other origin is refused

## MODIFIED Requirements

### Requirement: Startup options

The executable SHALL distinguish the listener mode `serve` from the local commands `status`, `tasks`, `tasks follow` and `plan` and from `helper`. `serve` SHALL listen on the socket from systemd, on `127.0.0.1` at the one `--port` from 1 to 65535, or else on its private socket. Local commands and the helper SHALL NOT open a TCP listener or accept listener options. No mode SHALL read a configuration file.

#### Scenario: Explicit port

- **WHEN** an unprivileged user starts `zino serve --port 18082`
- **THEN** the login page is available on `127.0.0.1:18082` only, and the output names the risk

#### Scenario: Invalid mode or options

- **WHEN** the command is missing, the options conflict, or a port is invalid or repeated
- **THEN** startup fails before creating a listener and never falls back to another mode

#### Scenario: Mixed command forms

- **WHEN** the caller runs `tasks --port 8080`, `status --read-only`, `tasks follow extra`, `helper --port 8080` or `plan --port 8080`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts

#### Scenario: Invalid dataset grant syntax

- **WHEN** `--datasets` is missing its argument, names a dataset twice, is combined with `--read-only` or is supplied outside `helper`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts
