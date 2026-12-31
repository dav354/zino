## ADDED Requirements

### Requirement: Values change in their cell

The ARC limits, the module parameters and the settings of the NFS server SHALL be edited in the cell of their running value. Each row that can change SHALL have **Edit** at its end, and a double click on the row SHALL do the same. The field SHALL fit the type and say what it takes. A change SHALL only go into a draft; nothing SHALL be applied without its review.

#### Scenario: Keyboard

- **WHEN** the operator presses Enter on **Edit**, types another value and presses Enter again
- **THEN** the cell shows the old and the new value, the bar of the draft counts the change, and **Edit** has the focus

#### Scenario: Double click

- **WHEN** the operator double-clicks a row
- **THEN** its field opens, and a further double click selects text without closing or changing it

#### Scenario: Go back

- **WHEN** the operator presses Escape, or leaves a field without a change
- **THEN** the value stands there as before, and the draft is unchanged

#### Scenario: Leave a changed field

- **WHEN** the focus leaves a field with another text
- **THEN** the field stays with that text, and the draft is unchanged

#### Scenario: Refused value

- **WHEN** the operator saves a value that the server refuses
- **THEN** the field keeps it with the reason beside it, and the draft is unchanged

#### Scenario: Two changes together

- **WHEN** the operator changes two parameters and opens the review
- **THEN** it holds both, and one Apply changes both

#### Scenario: Take one out

- **WHEN** the operator takes one of two changes out of the draft at its row
- **THEN** that row shows the running value alone, and the other change stays

#### Scenario: Nothing moves

- **WHEN** a field opens, also with an error
- **THEN** no row or column of the table changes its place or size

#### Scenario: May only look

- **WHEN** a viewer, or anyone without the grant of the helper, opens the page
- **THEN** the values are text without **Edit**, a field or a draft

#### Scenario: Without scripts

- **WHEN** the browser runs no scripts
- **THEN** **Edit** opens a page with the same field, and the same checks count

#### Scenario: One warning

- **WHEN** the operator may change module parameters
- **THEN** their risk is named once above the list and in the review, and not at each field
