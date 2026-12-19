## ADDED Requirements

### Requirement: Authorized event stream

Task, history and event routes SHALL require the same session as live inventory in `serve`, and the demo SHALL stream only synthetic data. An open stream SHALL NOT count as session activity; only a keepalive from a visible page SHALL.

#### Scenario: Stream without a session

- **WHEN** a client opens the task list, history or event stream without a valid session
- **THEN** it receives no task, history or host details

#### Scenario: Session ends during a stream

- **WHEN** the user signs out or the session expires while a stream is open
- **THEN** the stream ends and does not resume without a new login

#### Scenario: Visible and hidden panels

- **WHEN** one page with the task panel stays visible and another stays hidden for longer than the idle timeout
- **THEN** the visible page keeps its session until the absolute limit and the hidden page's session expires

#### Scenario: Demo stream

- **WHEN** a client follows events in demo mode
- **THEN** it receives synthetic tasks and the demo makes no host call
