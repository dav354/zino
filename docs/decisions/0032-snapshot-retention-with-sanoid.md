# 0032. Schedule snapshots and retention with sanoid

**Status:** Accepted, guest probe pending; scheduled for 0.5

## Context

Snapshot schedules must keep running after zfsui is removed ([vision](../../VISION.md#promises-worth-testing)). OpenZFS can take and destroy snapshots but has no retention policy, and Debian's ZFS timers cover only scrub and TRIM. A timer that calls the zfsui binary would stop working after uninstall.

Debian 13 [packages sanoid 2.2.0](https://packages.debian.org/trixie/sanoid) with systemd units. It reads one `sanoid.conf` per configuration directory and [cannot include further files](https://github.com/jimsalterjrs/sanoid/issues/1060), so a fragment next to an operator's own file is not possible.

## Decision

- Use sanoid as an optional package for snapshot schedules and retention. Without it, zfsui offers manual snapshots and explains what is missing.
- Never edit `/etc/sanoid/sanoid.conf`. Show its policies as **External**.
- Write zfsui's policies to a separate configuration directory and run them from a separately named native service and timer that call `/usr/sbin/sanoid --configdir`. Give that instance its own cache and run directories.
- Refuse a policy for a dataset that another schedule already covers, including an external sanoid policy or `zfs-auto-snapshot`.
- Uninstall leaves the directory, service and timer in place.

## Alternatives

- Our own retention code would need zfsui installed and would duplicate a tested tool.
- `zfs-auto-snapshot` stores its policy in ZFS properties but has fixed intervals and prunes by count per label.
- Generated shell scripts would survive uninstall but leave the operator with unmaintained code that destroys snapshots.

## Consequences

zfsui depends on sanoid's configuration format and naming, and installs a Perl package on hosts that use schedules. Before implementation, probe in the Debian guest: two instances side by side, the package's own timer and cron job without a configuration file, holds and clones during pruning, and schedules after uninstall and reboot. Compare syncoid when planning replication in 0.8.
