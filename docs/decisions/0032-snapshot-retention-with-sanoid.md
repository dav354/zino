# 0032. Schedule snapshots and retention with sanoid

**Status:** Accepted; used by [Schedule maintenance](../../openspec/changes/schedule-maintenance/proposal.md)

## Context

Snapshot schedules must keep running after Zino is removed ([vision](../../VISION.md#promises-worth-testing)). OpenZFS can take and destroy snapshots but has no retention policy, and Debian's ZFS timers cover only scrub and TRIM. A timer that calls the Zino binary would stop working after uninstall.

Debian 13 [packages sanoid 2.2.0](https://packages.debian.org/trixie/sanoid) with systemd units. It reads one `sanoid.conf` per configuration directory and [cannot include further files](https://github.com/jimsalterjrs/sanoid/issues/1060), so a fragment next to an operator's own file is not possible.

## Decision

- Use sanoid as an optional package for snapshot schedules and retention. Without it, Zino offers only manual snapshots.
- Never edit `/etc/sanoid/sanoid.conf`. Show its policies as **External**.
- Write Zino's policies to a separate configuration directory and run them from a separately named native service and timer that call `/usr/sbin/sanoid --configdir`. Give that instance its own cache and run directories, which do not outlive a run.
- Name snapshots and end days in UTC, like the packaged sanoid. Names stay unique when the clock is set back, and Samba finds them for Previous Versions.
- Warn, but do not refuse, if another tool already schedules snapshots of the dataset, such as an external sanoid policy or `zfs-auto-snapshot`. Two instances of sanoid delete each other's snapshots, so the shorter retention wins, and the warning says so.
- Allow changes only with the helper option `--schedules`, and a policy also needs a `--datasets` grant that covers its dataset, because retention destroys snapshots.
- Uninstall leaves the directory, service and timer in place.

## Alternatives

- Our own retention code would need Zino installed and would duplicate a tested tool.
- `zfs-auto-snapshot` stores its policy in ZFS properties but has fixed intervals and prunes by count per label.
- Refusing a second schedule avoids surprises, but Zino informs and the operator decides.
- Local time in the names repeats an hour each autumn.
- Generated shell scripts would survive uninstall but leave the operator with unmaintained code that destroys snapshots.

## Consequences

Zino depends on sanoid's configuration format and naming, and installs a Perl package on hosts that use schedules. sanoid reports success when a snapshot fails, so Zino judges a schedule by its snapshots. The [design](../../openspec/changes/schedule-maintenance/design.md#measured) holds what guests with Debian, Ubuntu and the packages of Proxmox VE showed. Compare syncoid when planning replication in 0.8.
