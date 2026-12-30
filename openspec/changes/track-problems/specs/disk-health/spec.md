## ADDED Requirements

### Requirement: Identity of a disk that is gone

The pool page and the page of a disk SHALL show the last known model, serial number and size of a member that no longer answers, marked as remembered with its time. What the disk itself reports SHALL win over the memory.

#### Scenario: Dead disk

- **WHEN** a member fails and its device disappears
- **THEN** both pages still show its serial number, with the day it was last read

#### Scenario: Another disk under the former name

- **WHEN** a new disk takes the kernel name of the dead member
- **THEN** the member keeps the remembered serial number and never shows that of the new disk

#### Scenario: Never seen

- **WHEN** a member was already gone when Zino first ran
- **THEN** the page shows the path that ZFS recorded and says that no serial number is known
