## MODIFIED Requirements

### Requirement: Read-only enforcement below the browser

The explorer SHALL reject storage and host mutations at every reachable backend boundary, except allowlisted maintenance operations that a signed-in session applies through a reviewed plan in `serve` without `--read-only` and that a running helper accepts.

#### Scenario: Direct write request

- **WHEN** an authenticated client attempts a property change, feature upgrade or any operation outside the allowlist through a direct request, or any write in read-only mode
- **THEN** the operation is rejected without dispatching a mutating command or privileged write request

#### Scenario: Invalid native target

- **WHEN** a request supplies a target that could be interpreted as a command option or refers outside the allowed inventory
- **THEN** the backend rejects it before invoking any host command for that target

#### Scenario: Cross-origin or anonymous write

- **WHEN** a write request lacks a valid session or comes from another origin
- **THEN** it is rejected before a plan is built or the helper is contacted

### Requirement: Startup options

The executable SHALL distinguish the `serve` and `demo` listener modes from the local commands `status`, `tasks` and `tasks follow` and from `helper [--read-only]`. Both listener modes SHALL bind only to `127.0.0.1`, use port 8080 by default and accept a single `--port` with a decimal value from 1 to 65535. Local commands and the helper SHALL NOT open a TCP listener or accept listener options. No mode SHALL read a configuration file.

#### Scenario: Explicit port

- **WHEN** an unprivileged user starts `zfsui demo --port 18082`
- **THEN** the demo is available on `127.0.0.1:18082` without login

#### Scenario: Invalid mode or options

- **WHEN** the command is missing, the options conflict, or a port is invalid or repeated
- **THEN** startup fails before creating a listener and never falls back to another mode

#### Scenario: Mixed command forms

- **WHEN** the caller runs `tasks --port 8080`, `status --read-only`, `tasks follow extra` or `helper --port 8080`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts
