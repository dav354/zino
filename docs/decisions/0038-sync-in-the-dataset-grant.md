# 0038. Let the dataset grant change `sync`

**Status:** Accepted

Extends the operations of [ADR 0023](0023-dataset-write-scope.md). The scope of the grant stays the same.

## Context

`sync` decides whether ZFS keeps its promise that a synchronous write is on stable storage. `disabled` speeds up some workloads but can lose confirmed writes in a crash. `always` protects programs that do not ask, and is slow without a log device. Operators change it today over SSH.

## Decision

`zfsui helper --datasets` may set and inherit `sync` on filesystems and volumes in its subtree, with `standard`, `always` and `disabled`. A review that leads to `disabled`, whether chosen or inherited, carries a warning. No typed confirmation is needed, because the change is reversible and destroys nothing by itself.

## Alternatives

- A separate grant for `sync` would protect against a caller that may already destroy datasets in the same subtree.
- Offering only `standard` and `always` would send operators back to SSH for the value they ask for most.
- Tying the warning to ECC memory would mislead: ECC does not protect against this loss.

## Consequences

An existing sudoers entry for `--datasets` allows more after an update. There is no release yet, so no installation is affected; later extensions of a grant need a release note.
