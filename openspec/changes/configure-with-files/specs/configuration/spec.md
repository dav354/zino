## ADDED Requirements

### Requirement: Two files with one format

Zino SHALL read its settings from `/etc/zino/config.toml` and from `.config/zino/config.toml` in the home of the person signed in. For each key the file of the person SHALL win over the file of the host, and the file of the host over the built-in value.

#### Scenario: Default of the host

- **WHEN** the file of the host sets `theme = "nord"` and a person has no file
- **THEN** every page of that person uses Nord

#### Scenario: Choice of a person

- **WHEN** the file of that person sets another theme but no text size
- **THEN** the pages use that theme with the text size of the host

#### Scenario: Second browser

- **WHEN** a person who chose a theme signs in with another browser
- **THEN** the first page already has that theme

#### Scenario: Before the sign-in

- **WHEN** nobody is signed in
- **THEN** the sign-in page uses the settings of the host

### Requirement: Errors in a file

A wrong file SHALL never keep Zino from starting or a page from opening. The settings page SHALL name the file, the line and the reason, and the next file SHALL count for the setting.

#### Scenario: Unknown theme

- **WHEN** a file names a theme that does not exist
- **THEN** the theme of the next file counts and the settings page names the line

#### Scenario: Broken file

- **WHEN** a file is no TOML
- **THEN** none of its settings counts and the settings page says where it breaks off

#### Scenario: Home not reachable

- **WHEN** the home of a person is missing or not mounted
- **THEN** the settings of the host count, and the settings page says why nothing can be saved

### Requirement: Saving a setting

The settings page SHALL write only the changed key into the file of the person and SHALL keep everything else in it. Zino SHALL NOT write the file of the host.

#### Scenario: File edited by hand

- **WHEN** a file with comments and an unknown key is there and the person chooses a theme
- **THEN** only the line of the theme changes

#### Scenario: Changed meanwhile

- **WHEN** the file changes between reading and saving
- **THEN** nothing is written and the page shows the present settings

#### Scenario: Back to the default

- **WHEN** a person resets a setting
- **THEN** its key leaves the file and the setting of the host counts

#### Scenario: Nothing in the browser

- **WHEN** settings are saved
- **THEN** the store of the browser has no entry of Zino

### Requirement: Favorite module parameters

A person SHALL be able to mark module parameters. The marked ones SHALL appear in a block above all others, in the order of the file, and the search SHALL find both.

#### Scenario: Parameter that does not exist here

- **WHEN** the list names a parameter that the running module does not have
- **THEN** the block leaves it out and the file keeps it
