## ADDED Requirements

### Requirement: Parameters and their sources

Zino SHALL show every parameter of the loaded ZFS module with its running value, its saved value, the file or kernel command line that sets it, and whether a change counts at once. It SHALL do so without a helper.

#### Scenario: Two files

- **WHEN** `zfs.conf` and `zino.conf` in `/etc/modprobe.d` set the same parameter
- **THEN** the page shows the value of `zino.conf` as saved and names that file

#### Scenario: Saved but not running

- **WHEN** the saved value differs from the running one
- **THEN** the page shows both and says that the saved one counts after a restart

#### Scenario: A limit that is ignored

- **WHEN** `zfs_arc_max` holds a value that ZFS does not use
- **THEN** the page shows the limit in use beside it

#### Scenario: Unclear sources

- **WHEN** the files and `modprobe` disagree on a saved value
- **THEN** no file is named, and the review of a change warns that the saved value may not count

### Requirement: Reviewed changes

Zino SHALL collect changes of parameters in a draft and apply them after one review. It SHALL warn about every parameter except the ARC limits, and about every value that will not count, and SHALL let the operator continue after a warning.

#### Scenario: Several parameters

- **WHEN** the operator changes an ARC limit and another parameter
- **THEN** one review shows both lines, what they override, which counts only after a restart and the build of the boot image if there is one

#### Scenario: Limit as a share of the memory

- **WHEN** the operator enters `50%` as an ARC limit
- **THEN** the draft holds that share in bytes, rounded down to whole MiB, the review shows size and share, and warnings apply to the bytes

#### Scenario: Another file has the last word

- **WHEN** a later file or the kernel command line sets the parameter
- **THEN** the review names it, warns that the saved value will not count after a restart, and can be applied

#### Scenario: A limit that the running module ignores

- **WHEN** the ARC maximum is below 64 MiB, not above the minimum or not below the memory of the host, or the ARC minimum is below 32 MiB or above the maximum
- **THEN** the form and the review warn that ZFS ignores it while it runs, claim nothing about a restart that was not measured, and it can be applied

#### Scenario: A limit that only runs or is only saved

- **WHEN** the operator saves the ARC limits as the form shows them, and one of them is not both running and saved
- **THEN** it goes into the draft, and nothing says that the host already has it

#### Scenario: One change leaves the draft

- **WHEN** the operator removes one change from the draft
- **THEN** the others stay, also if the module no longer has that parameter

#### Scenario: Reset

- **WHEN** the operator resets a parameter
- **THEN** only Zino's line for it goes, and the review names the value of another file or says that the default counts after a restart

#### Scenario: Only shown

- **WHEN** the operator looks at `spa_config_path`, or a request for the helper names it
- **THEN** the page shows its value without a way to change it, and the helper refuses the request

### Requirement: Values are tried before they are saved

The helper SHALL write a changeable parameter to the running module first and SHALL save nothing that the module refuses.

#### Scenario: Refused value

- **WHEN** the module refuses one of several values
- **THEN** the former running values return, no file changes and the result names the parameter

#### Scenario: Works only while the module runs

- **WHEN** the running module takes a word, such as `sse2` for `zfs_vdev_raidz_impl`, with which ZFS does not load
- **THEN** the form names it without offering it, the helper refuses it, and if it runs already, undo brings it back

#### Scenario: Nobody has tried it

- **WHEN** Zino does not know whether ZFS loads with a word or text
- **THEN** the review says so, and the change can be applied

#### Scenario: Value with spaces

- **WHEN** the operator saves a value of several words, such as that of `zio_taskq_read`
- **THEN** the module runs with exactly this value, also after a restart

#### Scenario: Ignored value

- **WHEN** ZFS accepts an ARC limit but keeps the former one in use
- **THEN** the value is saved and the result names the limit in use

#### Scenario: Only at the next start

- **WHEN** a parameter cannot change while the module is loaded
- **THEN** the review says that a mistake shows only at the next start

### Requirement: Only a file of its own

The helper SHALL write saved values only to `/etc/modprobe.d/zino.conf` and SHALL accept no name or value that could add another line or option.

#### Scenario: Changed by hand

- **WHEN** that file holds anything that Zino does not write
- **THEN** Zino leaves it alone and refuses the change

#### Scenario: Forged value

- **WHEN** a request holds an unknown name, or a value with a line break, a quote or a backslash
- **THEN** the helper refuses it and writes nothing

#### Scenario: Zino is removed

- **WHEN** Zino is gone and the host restarts
- **THEN** the saved values still count

### Requirement: Boot image

On a host that boots from ZFS, the helper SHALL build the boot image for the newest and the running kernel after a change, SHALL check the free space for it before it writes anything, and SHALL take the change back if the build fails.

#### Scenario: Next start

- **WHEN** a change succeeded and the host restarts
- **THEN** ZFS runs with the saved values

#### Scenario: Too little space

- **WHEN** `/boot`, a boot partition or `/var/tmp` has no room for the new image
- **THEN** no value or file changes, and the result names the partition and the missing space

#### Scenario: Older kernels

- **WHEN** a third kernel is installed that is neither the newest nor the running one
- **THEN** its image stays as it was, and the review says that it keeps the former values

#### Scenario: Failed build

- **WHEN** the build fails, for example in a hook, and the next one works
- **THEN** the former file and running values return, the image is built again and the result says that nothing changed

#### Scenario: Failed way back

- **WHEN** that second build fails too, for example because a boot partition filled up meanwhile
- **THEN** the result warns against a restart and names the command that must succeed first

#### Scenario: Interrupted build

- **WHEN** an image is older than a file that sets a parameter
- **THEN** the page says so and offers to build it

#### Scenario: No known way to build

- **WHEN** the host boots from ZFS and has no `update-initramfs`
- **THEN** Zino saves nothing and says why

#### Scenario: Another root file system

- **WHEN** `/` is not on ZFS
- **THEN** no image is built
