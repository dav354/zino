## ADDED Requirements

### Requirement: Accurate static preview guide

The static guide SHALL distinguish verified commands from plans, explain access limits and remain usable without a running zfsui process.

#### Scenario: First visit

- **WHEN** a reader follows the preview guide at a project subpath
- **THEN** the warning and internal navigation work, available commands match the tested revision and future examples are labeled before use

#### Scenario: Local demonstration only

- **WHEN** a reader opens the demo instructions
- **THEN** the page explains running synthetic data on a laptop or VM, serves no interactive demo, asks for no credentials and makes no requests to a NAS or local API

#### Scenario: Read-only troubleshooting

- **WHEN** an operator cannot sign in or read journal history
- **THEN** the guide distinguishes the invoking-account requirement from journal permissions, explains the scope of journal access and offers no root fallback

#### Scenario: Offline assets

- **WHEN** the locally built guide is served with external network requests blocked
- **THEN** all required assets resolve locally and the output contains only approved documentation and assets, not guest reports or private configuration
