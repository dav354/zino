## MODIFIED Requirements

### Requirement: Startup options

The executable SHALL distinguish the `serve` and `demo` listener modes from the local commands `status`, `tasks` and `tasks follow` and from `helper [--read-only | [--datasets DATASET] [--pool NAME]... [--disk PATH]...]`. Both listener modes SHALL bind only to `127.0.0.1`, use port 8080 by default and accept a single `--port` with a decimal value from 1 to 65535. Local commands and the helper SHALL NOT open a TCP listener or accept listener options. No mode SHALL read a configuration file.

#### Scenario: Explicit port

- **WHEN** an unprivileged user starts `zfsui demo --port 18082`
- **THEN** the demo is available on `127.0.0.1:18082` without login

#### Scenario: Invalid mode or options

- **WHEN** the command is missing, the options conflict, or a port is invalid or repeated
- **THEN** startup fails before creating a listener and never falls back to another mode

#### Scenario: Mixed command forms

- **WHEN** the caller runs `tasks --port 8080`, `status --read-only`, `tasks follow extra` or `helper --port 8080`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts

#### Scenario: Invalid dataset grant syntax

- **WHEN** `--datasets` is missing its argument, repeated, combined with `--read-only` or supplied outside `helper`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts

#### Scenario: Invalid pool or disk grant syntax

- **WHEN** `--pool` or `--disk` is missing its argument, names the same pool or disk twice, is combined with `--read-only` or supplied outside `helper`, or `--disk` is not below `/dev/disk/by-id/`
- **THEN** usage fails with exit 2 before a host query, socket or listener starts
