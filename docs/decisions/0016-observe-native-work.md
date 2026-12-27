# 0016. Observe native work without privileges

**Status:** Accepted

## Context

0.2 must show a scrub started over SSH, survive a browser close and a restart of `serve`, and recover the running task without duplicates. [ADR 0006](0006-systemd-task-management.md) originally covered this together with scheduling, which cannot be accepted before the installer exists. The [task observation lab](../../tests/vm/README.md#native-tasks) on Debian 13 and OpenZFS 2.3.9 found:

- An unprivileged reader gets scrub, resilver and TRIM progress from `zpool status -jpt`. A scan keeps its `start_time` across pause, resume and a restarted timer unit. TRIM is reported per leaf vdev and has no stable start time.
- `zpool events` and `zpool history` are denied without root. There is no JSON event output.
- ZED logs every scan and TRIM event to journald. Reading the system journal needs `systemd-journal` (or `adm`) membership. ZED lines name the pool, not its GUID.
- Unit state and timers are readable over D-Bus with `systemctl` and no extra groups. Stopping `zfs-scrub@.service` pauses the scrub, and the next invocation resumes the same scrub.
- Debian also schedules scrubs and TRIM from `/etc/cron.d/zfsutils-linux`, which leaves no unit behind.

Running `serve` as root through `sudo` was considered. It would contradict [ADR 0004](0004-privilege-separation.md) and [ADR 0013](0013-foreground-login.md), and the lab shows it is not needed for 0.2.

## Decision

- Treat `zpool status -jpt` as the source of truth for running and last completed work. Identify a scrub or resilver by pool GUID, function and `start_time`. Identify TRIM by pool GUID alone: at most one TRIM entry per pool, replaced by the next run.
- Attribute an origin only from evidence: a matching active `zfs-scrub@` or `zfs-trim@` unit means the timer unit. So does the journal, if it shows that the unit started at most 60 seconds before the scrub and had not ended; `serve` reads it once per scrub, because the unit may have ended before `serve` looked. Anything else is external with an unknown initiator. Never infer an actor from it. The task list names an account only for work that a change of this `serve` started, matched by pool, kind and a start while its command ran. TRIM reports no start time and stays without one.
- Read history from journald with fixed `journalctl` arguments and bounded output: ZED lines and messages for the ZFS units. Without journal access, report history as denied; live tasks still work.
- Read unit state with fixed `systemctl show` and `systemctl list-units` arguments. Defer `zbus` until Zino controls units ([ADR 0006](0006-systemd-task-management.md)).
- Keep no durable event store. After a restart or a gap, rebuild from a fresh observation. A task that vanishes without a terminal state becomes unknown, not completed.
- Never escalate. No helper, `sudo` or root fallback for these reads. The foreground operator may add their own account to `systemd-journal`; Zino does not change group membership.

## Alternatives

Running `serve` as root reads events and history directly but makes every web bug a root bug, and it breaks the foreground login policy. A privileged helper for `zpool events` and `zpool history -il` is possible under ADR 0004; reconsider it when attributing actors becomes a requirement. Following ZED through a zedlet or socket would need host configuration. Parsing human-readable `zpool status` loses exact byte counts.

## Consequences

Initiators stay unknown for SSH and cron work. History depends on journal retention and group membership. A TRIM completed and restarted while Zino was down is indistinguishable from one long TRIM. A scan cancelled and restarted within one second would share an identity. The guest scenario [`e2e-explorer`](../../tests/vm/README.md#browser-scenarios) proves that two clients find the same scrub again after a restart of `serve`.
