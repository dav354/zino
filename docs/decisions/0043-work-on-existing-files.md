# 0043. Run long work on files in the helper

**Status:** Accepted; unlike the writes of [ADR 0030](0030-native-writes-run-to-completion.md), such jobs can be stopped

Extends the operations of [ADR 0023](0023-dataset-write-scope.md). The scope of the grant stays the same.

## Context

New compression or a new record size applies only to blocks written later. `zfs rewrite` (OpenZFS 2.3.4) stores existing files again, but keeps their record size. That needs a copy into a new dataset. Both can take days, while every other write ends within the helper's deadline and holds the write lock ([ADR 0030](0030-native-writes-run-to-completion.md)).

## Decision

- The helper runs one such job at a time, next to normal requests. A file beside its socket holds the plan, the current step and the result, and the job locks it. The write lock is taken only for single native commands.
- `serve` asks for the job, shows it in the task panel and can stop it. Reading and stopping need the same dataset grant as starting.
- Rewriting runs `zfs rewrite -r -x` in the mounted filesystem, with `-P` if the pool has `physical_rewrite` enabled (OpenZFS 2.4). Blocks then keep their birth time and stay out of incremental sends. Zino does not enable the feature. On OpenZFS 2.4.4, after rewriting 126 MB, the next incremental send had 126 MB without `-P` and 8 KB with it.
- For a record size, check the reviewed starting size, mount the original read-only, create `NAME-new` with the same local properties and remember its GUID. Copy with `rsync`, remount the copy read-only and compare every file by checksum. Recheck both datasets before swapping the names. Stop is refused once the swap starts. The original stays as `NAME-old`. On failure, clean up only the datasets identified by their original GUIDs. A rollback stays possible meanwhile, also on the read-only filesystem, and GUID and settings do not show it. So the job compares what was written since the newest snapshot before the swap, and an older copy replaces nothing. In guests with OpenZFS 2.3.9, 2.4.1 and 2.4.4 this value stayed the same while reading and with new or older destroyed snapshots, and a rollback set it to 0. If that snapshot is gone, the job takes the newest one left. Without any of them it stops, because it cannot tell. The probes showed that `zfs rewrite` ends cleanly on SIGTERM, that ZFS refuses `remount,ro` while a file is open for writing, and that `rsync` prints nothing in checksum mode when both sides match. Mounting does not bring back an NFS export, so a shared dataset needs `zfs share` afterwards.
- `rsync` is optional. Without it, Zino offers no change of the record size for existing files.
- Refuse what a copy would lose or break: pool roots, volumes, children, reservations, keys of its own and mountpoints outside ZFS.

## Alternatives

- A transient systemd unit per job survives a restart of the helper, but moves authorization and the swap out of the process that checks them. [ADR 0006](0006-systemd-task-management.md) still covers scheduled work.
- Copying while programs write needs repeated passes and still cannot prove that both sides match.
- `zfs send` keeps the record size.
- Replacing each file in place loses hard links and is open to writes during the copy.

## Consequences

Programs cannot write to the dataset during the copy, and it is unmounted for a moment. The copy needs the space of the live data, a rewrite with snapshots up to the same. Snapshots stay with the original. If the helper dies during a job, the next one reports an unknown outcome and the original may stay read-only until it is mounted again.
