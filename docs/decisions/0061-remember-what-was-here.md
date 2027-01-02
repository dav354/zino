# 0061. Remember pools and disks that were here

**Status:** Accepted; used by [Track problems](../../openspec/changes/track-problems/proposal.md)

## Context

Zino reads only what is there now. A host with three pools looks healthy after a restart that imported two of them. A dead disk no longer tells its serial number, and that number is what the operator needs in front of the case. Both need knowledge of an earlier moment, but [ADR 0002](0002-system-as-source-of-truth.md) rules out a stored inventory that competes with the system.

## Decision

- `serve` keeps one file, `/var/lib/zino/seen.json`: each pool by GUID with its name and when it was last seen, its members by VDEV GUID with model, serial number and size, and which warnings a person muted.
- A muted warning is stored under all that makes it what it is, such as its severity, the pool, its state and the failed disks. A worse one is another warning and shows. It stays muted until its end, also if the problem goes away in between.
- The file only changes which warnings and names a page shows. No plan, no grant and no change reads it. Whatever the system says now wins.
- Without an open page Zino looks at its start and once an hour, with `zpool list` and `zpool status` only. Listing datasets could read from sleeping disks.
- Losing the file loses the memory and nothing else. It is written like the [metric history](0037-metric-history.md): replaced in one step, bounded in size, ignored with a line in the journal if damaged.
- A run by hand writes no file and remembers only as long as it runs.

## Alternatives

- **A list of expected pools in `/etc/zino/config.toml`** is explicit and can come from Ansible. It warns only operators who wrote it, and the [configuration file](0052-configuration-files.md) holds only settings of Zino, not pools.
- **`/etc/zfs/zpool.cache`** is a binary file without a stable format, and an exported pool leaves it.
- **The journal** knows a pool only as long as its entries are kept.
- **A user property of each VDEV** stays with the pool, but nobody can read it while the pool is missing, and each new disk would need a write as root.

## Consequences

Zino cannot tell an exported pool from a lost one, because the search for importable pools needs root. It says that the pool is not imported and leaves the judgement to the operator. A pool that comes and goes, such as a backup on USB, warns until somebody says so once. After a crash or a power cut, the time a pool was last seen can be up to an hour too early. The file holds serial numbers and is readable only by the account `zino`. A `serve` that was taken over could empty it, but could as well lie on the page.
