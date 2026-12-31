# Edit module parameters

**Status: approved on 2026-12-25.** Part of 0.5, before the schedules. [ADR 0051](../../../docs/decisions/0051-module-parameters.md) holds the decisions.

## Why

The memory limit of the ARC is the setting that operators of a small NAS or a virtualization host change most, and it is not a property of a pool. Today it takes a file, a build of the boot image and a way to tell whether the value counts. The kernel accepts limits that ZFS then ignores, and a single invalid value keeps a host that boots from ZFS from starting.

## What Changes

- The **Host** page lists every parameter of the module `zfs`: the ARC limits first, then the others with a search field.
- Each shows the running value, the saved value with the file that sets it, and whether a change counts at once or after a restart.
- Changes wait in a draft. One review shows the lines, what they replace and the commands.
- The helper tries a value on the running module before it saves it, and writes only `/etc/modprobe.d/zino.conf`.
- On a host that boots from ZFS it also builds the boot image, if the boot partitions have room for it, and takes everything back if that fails.
- A new helper option, `--module-parameters`, allows this.

The maintainer decided that every parameter except `spa_config_path` can be edited, all but the ARC limits with a warning, that Zino warns and never blocks a choice, and that it builds the image itself.

Not in this change: parameters of other modules such as `spl`, the kernel command line, profiles and advice on values.

## Capabilities

### New Capabilities

- `module-parameters`: [what the page shows, what a change checks and how it is undone](specs/module-parameters/spec.md).

### Modified Capabilities

- `write-helper`: [the new grant](specs/write-helper/spec.md).

## Impact

No new dependency. New privileged code writes to `/sys/module/zfs/parameters/` and `/etc/modprobe.d/` and starts `update-initramfs`. The guest lab needs a guest that boots from ZFS. See the [design](design.md) and the [tasks](tasks.md).
