# Share datasets over SMB and NFS

**Status: proposed for review.**

## Why

A dataset is of little use on a NAS until another machine can reach it. Doing that by hand means two file formats, two services and several traps: an export of a dataset that is not mounted shows the empty directory below it, one wrong value stops Samba from starting, and a client that is already connected keeps its access after a share is removed. See the [measurements](design.md#measured).

## What Changes

- List every SMB share and NFS export of the host under **Shares** and on the dataset's **Sharing** tab, with its origin: managed by Zino, by OpenZFS (`sharenfs`, `sharesmb`) or external. Show conflicts, and exports that are saved but not active.
- Add, change and remove managed shares of mounted filesystems. SMB: name, comment, and read or write access per account or group. NFS: clients or networks with read or write access, `sync`, `root_squash`, security flavour and descendants.
- Collect such changes as a draft, review them as one difference with the checks of the native tools, then apply them together. The draft stays visible above every page until it is applied or discarded.
- Set, disable, enable and remove SMB passwords of existing Linux accounts.
- Show who is connected to an SMB share, and disconnect them when their access changes.
- Set owner, group and mode of the top directory of a shared filesystem, so that the allowed accounts can use it.
- Share a dataset again after unlocking it if `sharenfs` or `sharesmb` says so.

Not in this change: creating Linux accounts and groups, POSIX ACLs, changing files below the top directory, guest access, NFS server settings, Previous Versions, Time Machine, adopting external shares and the combined dataset and share wizard. They stay in the [roadmap](../../../ROADMAP.md#04--interface-and-native-file-sharing).

## Capabilities

### New Capabilities

- `network-shares`: [Shares, drafts, SMB accounts and connections](specs/network-shares/spec.md).

### Modified Capabilities

- `write-helper`: [Grants for shares and SMB accounts](specs/write-helper/spec.md).
- `dataset-lifecycle`: [Shares follow their dataset](specs/dataset-lifecycle/spec.md).

## Impact

Two new helper options, new typed requests, two owned files and new pages. `samba` and `nfs-kernel-server` are optional native packages; without them the feature does not appear. No new Rust dependency. See the [design](design.md) and [tasks](tasks.md).
