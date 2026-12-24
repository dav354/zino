# Design

**Proposed for review.** It extends [the shares](../share-datasets/design.md) and keeps their draft, checks and owned files.

## To measure first

Nothing below is implemented before a guest has answered these. The answers replace this list.

- Which of `vfs_fruit`, `streams_xattr` and `catia` a Debian Samba ships without another package, and what a missing one does to the whole server.
- Whether `shadow_copy2` finds snapshots through `.zfs/snapshot` with `snapdir=hidden`, with names of several patterns, and in a share whose dataset has mounted children.
- Whether `nfs.conf.d` is read on all three systems, and which settings need a restart that interrupts clients.
- What `zfs set mountpoint` does while a file is open, and which children move along.

## Mountpoint

The form offers the inherited path and a path of one's own. The helper mounts as root, so a free choice could hide a system directory. It accepts only a path that is missing or an empty directory, below parents that belong to root and that nobody else may write to, and never one in a directory of the system such as `/etc`, `/usr`, `/var/lib` or `/home` itself. A change names every child that moves along, and is refused while Zino shares one of them.

## One form for a dataset and its share

It reuses the parts of the existing forms and makes one plan of the existing steps: create, permissions, then share. The review lists all of them. They run one after the other and stop at the first failure. What is done stays and is named, because destroying a new dataset automatically would be worse than keeping it.

## Adoption

Zino never edits a foreign file. The preview shows the share as Zino would write it, options that Zino cannot express, and the lines to remove. As long as the foreign definition exists, the name or path is taken and Zino writes nothing. After its removal the prepared share waits in the draft.

## NFS server

`/etc/nfs.conf.d/zino.conf` holds versions and threads only. A value from another file is shown with its origin. The review warns if a restart interrupts clients. Clients come from `/proc/fs/nfsd/clients`, which only root can read, so the helper passes on the address, version and name.

## SMB switches

| Switch            | Writes                                                          | Warning                                                                             |
| ----------------- | --------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| Mac clients       | the modules for Mac metadata, optionally as Time Machine target | Existing metadata files look different afterwards; Time Machine needs a size limit. |
| Previous Versions | `shadow_copy2` on `.zfs/snapshot`                               | Every reader of the share sees former versions, also of files deleted since.        |
| Guest access      | `guest ok`, read-only unless chosen otherwise                   | Everyone in the network gets in without a password.                                 |

Mac options affect the whole server if other shares lack them. If the measurement confirms that, the form says so.

## Alternatives

- **Free Samba options in a text field** would cover every wish, but `root preexec` and `include` make that a root shell.
- **Editing the foreign file for adoption** saves the administrator a step and breaks the promise that Zino never touches it.
