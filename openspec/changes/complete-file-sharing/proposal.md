# Complete file sharing

**Status: proposed for review.** The maintainer decided on 2026-12-24 that all of it belongs to 0.4.0.

## Why

Shares, accounts and permissions work, but a new share still takes four separate forms, a dataset can only be mounted where OpenZFS puts it, and an existing share stays view-only without a way over to Zino. Macs, Windows Previous Versions and guests need options that Zino does not write.

## What Changes

- Choose the mountpoint when creating a filesystem, and change it later.
- Create a dataset, its permissions and its share in one form with one review.
- Preview the adoption of an external share: what Zino would write, what differs and which lines the administrator removes.
- Change NFS versions and threads in a file of its own, and show connected NFS clients.
- Offer Previous Versions, guest access and Time Machine per SMB share, and the options for Mac clients for all shares together.

Not in this change: editing `smb.conf`, `/etc/exports` or `sharenfs`, snapshot schedules, printers, domain membership, and Kerberos for NFS.

## Capabilities

### Modified Capabilities

- `dataset-lifecycle`: [Choose the mountpoint](specs/dataset-lifecycle/spec.md).
- `network-shares`: [Options, server settings, clients, adoption and the common form](specs/network-shares/spec.md).

## Impact

New typed values in existing requests, one new owned file in `/etc/nfs.conf.d/` and no new package or Rust dependency. See the [design](design.md) and [tasks](tasks.md).
