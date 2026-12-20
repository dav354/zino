## ADDED Requirements

### Requirement: Dashboard metrics

The dashboard SHALL identify current ARC, CPU, pressure, network and disk readings with units, freshness and source. Other pages SHALL NOT subscribe to metrics.

#### Scenario: Current and missing values

- **WHEN** a dashboard receives a partial sample
- **THEN** available values show units and sample time, unavailable measurements are distinguished from zero and demo readings remain labeled

#### Scenario: Interrupted metrics connection

- **WHEN** the metrics stream disconnects while task updates continue
- **THEN** retained measurements are marked stale until a new sample arrives and neither the task state nor its connection status changes as a result

#### Scenario: Dashboard without scripting

- **WHEN** the operator opens the dashboard with scripts disabled
- **THEN** the page explains that live metrics need scripting, keeps inventory accessible and requests no metrics stream
