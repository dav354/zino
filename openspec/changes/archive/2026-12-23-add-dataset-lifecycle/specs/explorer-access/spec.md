## ADDED Requirements

### Requirement: Typed confirmation for destructive plans

The explorer SHALL issue a plan for an irreversible operation only with a confirmation the operator typed after reviewing it, matching the exact target name, and SHALL bind that confirmation to the single plan.

#### Scenario: Wrong or missing confirmation

- **WHEN** the typed name differs from the target in any character, or is missing
- **THEN** nothing runs and the preview is shown again without the typed text

#### Scenario: Stale destructive plan

- **WHEN** the target or its dependents change after confirmation
- **THEN** nothing runs, and a fresh review requires typing the name again
