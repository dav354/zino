## ADDED Requirements

### Requirement: Copy native commands

Each block of native commands SHALL have a button that copies exactly the commands shown. The page SHALL say that it worked, also to a screen reader. Without scripts or without access to the clipboard the text SHALL stay selectable and the button SHALL NOT pretend to work.

#### Scenario: Several commands

- **WHEN** a review shows three commands and the operator copies them
- **THEN** the clipboard has three lines in the order in which they run

#### Scenario: Change with a passphrase

- **WHEN** a review concerns an encryption key
- **THEN** the copied command holds no passphrase and lets `zfs` ask for it

#### Scenario: Clipboard refused

- **WHEN** the browser refuses the clipboard
- **THEN** the commands are selected instead, and the page says so
