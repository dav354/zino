# 0041. Read SMART data through the helper

**Status:** Accepted

Extends the operations of [ADR 0022](0022-foreground-helper.md). Who may use the helper stays the same.

## Context

`smartctl` needs root to talk to a disk. The rest of the explorer reads as the signed-in account. The output contains serial numbers and texts chosen by the disk.

## Decision

- The helper accepts a request with a pool and the GUID of a member, never a path or option. It finds the device in its own `zpool status` and runs `smartctl -n standby,3 -j -x` on the whole disk. This works with `--read-only` and with every grant, since it changes nothing.
- The helper parses the output as root and answers with known fields of limited length, never with raw text.
- The page of a disk reads when it is opened. The dashboard and the page of a pool start a reading of the temperatures that are older than ten minutes, one disk after the other, and do not wait for it. Without an open page nothing reads disks.

## Alternatives

- Adding the account to the group `disk` would allow it to read and write every block.
- `/sys` has temperatures without root, but only for NVMe or with the module `drivetemp`.
- Recording temperatures in the [metric history](0037-metric-history.md) would wake the helper every few minutes and can keep a disk from sleeping. The page of a disk shows what the disk recorded itself.
- The state files of `smartd` are readable without root, but exist only where it is configured.

## Consequences

Any process of the account can read the SMART data and serial numbers of pool members while a helper runs. A slow disk delays its page by up to ten seconds. With NVMe disks `smartctl` ignores the standby option; they wake by themselves in milliseconds. The guest reads emulated SATA and NVMe drives; no real disk was read through Zino in a test.
