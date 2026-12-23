## ADDED Requirements

### Requirement: Controls only with write access

The explorer SHALL show maintenance controls only in `serve` without `--read-only`.

#### Scenario: Read-only pool page

- **WHEN** `serve --read-only` renders a pool page, or a client posts directly to a write route there
- **THEN** no control is shown and the request is refused without contacting a helper

## REMOVED Requirements

### Requirement: No controls without write access

**Reason**: The demo command is gone; its data moved to a test program.

**Migration**: See the requirement "Controls only with write access".
