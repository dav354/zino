# Design

**Proposed for review.** It extends [the shares](../share-datasets/design.md) and keeps their draft, checks and owned files.

## Measured

On 2026-12-24 with two Debian 13 guests, OpenZFS 2.3.9, Samba 4.22.11 and nfs-utils 2.8.3, the packages also on Ubuntu 26.04:

| Finding                                                                                                                                                                                                      | Consequence                                                                                                     |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------- |
| `zfs set mountpoint` fails while a file or directory of the filesystem or a child is in use, and then nothing has moved.                                                                                     | Name the busy filesystem; nothing has to be undone.                                                             |
| Children with an inherited mountpoint move along, those with their own stay. The old directory of the filesystem is removed.                                                                                 | The review lists what moves.                                                                                    |
| OpenZFS mounts over a directory with contents, follows symlinks, accepts `..`, and gives two filesystems the same path. It creates missing parents as root with mode 0755.                                   | The helper checks all of it itself, right before the command.                                                   |
| Debian 13 and Ubuntu 26.04 ship `shadow_copy2`, `fruit`, `streams_xattr` and `catia` in the package `samba`.                                                                                                 | No further package. An unknown module only breaks its own share, but hides the share behind "bad network name". |
| `shadow_copy2` finds snapshots with `snapdir=hidden`, also files deleted since, and refuses to write to them.                                                                                                | `snapdir` stays as it is.                                                                                       |
| It reads the time from the name and with one pattern per share. A name without a time, such as `before-upgrade`, never appears. A pattern without the end of the name lists a version that cannot be opened. | The form offers the patterns found among the snapshots, and says how many of them fit.                          |
| Files in a mounted child list their versions, but none opens, even with `crossmountpoints`.                                                                                                                  | Say so in the form. A child needs a share of its own.                                                           |
| `testparm` warns if some shares use `fruit` and others do not: macOS then behaves unpredictably.                                                                                                             | One switch for all shares of Zino, not one per share. External shares without it are named.                     |
| Samba announces a Time Machine target itself while `avahi-daemon` runs. Without it nothing is announced.                                                                                                     | Name the missing service.                                                                                       |
| With Debian's `map to guest = Bad User`, an unknown name becomes a guest, a wrong password of a known one is refused. Other shares stay closed to guests, and the share stays read-only.                     | `guest ok` is enough. If `map to guest` differs, say that guests are refused.                                   |
| Files in `/etc/nfs.conf.d` count after `/etc/nfs.conf`, the last name wins. `reload` ignores versions and threads, only a restart applies them.                                                              | Compare with `nfsconf --get` after writing.                                                                     |
| A restart takes under a second. Clients with NFS 4.2 and 3 went on writing, one with 4.0 stood still for 102 seconds.                                                                                        | The review names connected clients with NFS 4.0.                                                                |
| `vers4=n` only decides about 4.0, 4.1 and 4.2 where no file names them. Without any version the server does not start.                                                                                       | Write every version, and leave at least one on.                                                                 |
| Restarting six times within ten seconds fails, because systemd limits `nfs-mountd` and `nfs-idmapd` to five starts.                                                                                          | A failed change needs two restarts, so nothing else tries again by itself.                                      |
| Only root can read `/proc/fs/nfsd/clients`. It names address and version. A mounted client with NFS 3 is missing, one with 4.0 stays for a while after it unmounted.                                         | The page says that clients with NFS 3 are not listed.                                                           |

## Mountpoint

The form offers the inherited path and a path of one's own. The helper mounts as root, so a free choice could hide a system directory. It accepts only a path that is missing or an empty directory, below parents that belong to root and that nobody else may write to, and never one in a directory of the system. A change names every child that moves along, and is refused while Zino shares one of them.

- **Directories of the system:** `/home` itself, and `/bin`, `/boot`, `/dev`, `/etc`, `/lib`, `/lib32`, `/lib64`, `/libx32`, `/proc`, `/root`, `/run`, `/sbin`, `/sys`, `/tmp`, `/usr` and `/var` with everything below. This excludes `/var/lib/vz` and `/var/www` too.
- **Spelling:** absolute, without `.`, `..`, empty parts or a `/` at the end, and only characters that a share can hold.
- **Taken:** the mountpoint of another dataset, mounted or not, also for the new place of a child. A directory that is a mount already counts as taken even if it is empty.
- **Inheriting again** passes the same checks, so it is refused below a parent whose top directory belongs to someone else. That person could put a symlink there.
- **Only a mounted filesystem moves,** and none that the host has in `/`, `/home` or another directory of the system. One with `legacy`, `none`, a temporary mountpoint or a locked key stays as it is.
- **Preview and Apply:** `serve` checks spelling, other datasets and shares. Only the helper sees the directories, so their refusal comes at Apply, before anything runs.

## One form for a dataset and its share

It reuses the parts of the existing forms and makes one plan of the existing steps: create, permissions, then share. The review lists all of them. They run one after the other and stop at the first failure. What is done stays and is named, because destroying a new dataset automatically would be worse than keeping it.

- **Before the creation,** the plans assume a mounted filesystem with the owner, mode and inherited properties that OpenZFS gives a new one, and leave out only its GUID. They are made again before each step. If more than the GUID differs, nothing further runs.
- **The draft** belongs to all shares of the host, so this review does not use it. While other changes wait there, it refuses to create a share.
- **The form** asks who may use the files and each share. The options of a share stay in its own form.

## Adoption

Zino never edits a foreign file. **Take over…** on the **Sharing** tab opens the usual form for the share, filled with what the other definition says. Above it stand the lines to remove or the command to run, and every setting that Zino does not write with its effect. A setting that may protect something, or that Zino does not know, adds a warning. Values of commands and unknown settings stay hidden, because they can hold passwords.

The form shows the result as usual and refuses to save while the other definition exists, also under another name. It keeps its values, so the administrator removes the definition and saves again. Only the open form remembers them: a draft entry that cannot be applied would block every other change. After it is closed, the usual empty form is left.

It is offered for a mounted filesystem in the grant whose mountpoint is the shared path. A share of a subdirectory, a home directory or an export that no file defines has no counterpart in Zino.

## NFS server

`/etc/nfs.conf.d/zino.conf` holds versions and threads only, always all five values, so that `nfsconf` has to know each of them. A value from another file is shown with its origin. Writing and restarting are one plan, because settings that wait for a restart would look like they count. The review warns that the restart interrupts clients. The helper passes on the address, version and name of the connected clients, which the page loads after the shares.

## SMB switches

| Switch                      | Writes                                                          | Warning                                                                      |
| --------------------------- | --------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| Mac clients, for all shares | the modules for Mac metadata, optionally as Time Machine target | Time Machine needs a size limit, or it fills the pool.                       |
| Previous Versions           | `shadow_copy2` on `.zfs/snapshot`                               | Every reader of the share sees former versions, also of files deleted since. |
| Guest access                | `guest ok`, read-only unless chosen otherwise                   | Everyone in the network gets in without a password.                          |

## Alternatives

- **Free Samba options in a text field** would cover every wish, but `root preexec` and `include` make that a root shell.
- **Editing the foreign file for adoption** saves the administrator a step and breaks the promise that Zino never touches it.
