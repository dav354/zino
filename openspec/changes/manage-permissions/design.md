# Design

## Measured

On 2026-12-24 in a disposable Debian 13 guest with OpenZFS 2.3.9, Samba 4.22.11 and acl 2.3.2:

| Finding                                                                                                                                                                                                                                | Consequence                                                                            |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| `acltype` is `off` by default. Reading or writing an ACL then fails with "Operation not supported". Setting it to `posix` works on a mounted filesystem at once and is inherited by its children.                                      | The review sets it together with the first ACL and names the children that inherit it. |
| Setting `acltype` back to `off` leaves the entries on disk but ignores them. Whoever only had access through an entry loses it.                                                                                                        | Zino warns before turning it off.                                                      |
| Files that exist keep their permissions. Only the default ACL of a directory reaches new files.                                                                                                                                        | Ask whether existing files should change too.                                          |
| `chmod` on a directory with an ACL changes its mask, and so what every named entry may do.                                                                                                                                             | With an ACL, edit the entries and never the mode alone.                                |
| `setfacl -R` walks into mounted children.                                                                                                                                                                                              | Zino walks itself and stays in the one filesystem.                                     |
| An ACL entry can name a number without an account.                                                                                                                                                                                     | Show the number and keep the entry.                                                    |
| Two accounts with write access in the default ACL: a file created by one over SMB is only readable for the other, because Samba's `create mask` limits the ACL mask. `inherit permissions = yes` lifts that for files and directories. | Zino's shares already set it.                                                          |
| `useradd -M -s /usr/sbin/nologin -U NAME` creates a locked account. `gpasswd -a` succeeds also for an existing member.                                                                                                                 | Use the native tools and compare the state afterwards.                                 |

## Access of a filesystem

The **Sharing** tab shows one row each for the owner, the group, everyone else and every named account and group. **Owner and permissions** there changes them, with **read**, **read and write** or **no access**. Special bits and entries that do not fit are shown as they are and stay unchanged.

Without named entries Zino changes only owner, group and mode, as today. Named entries need `acltype=posix`. Zino writes the same entries as the access ACL and the default ACL of the top directory. The mask always allows what the entries allow. It is never empty, because Linux then skips the ACL and an account without access would get what everyone else gets.

**Apply to existing files** is an action of its own in the same menu, so it also works without changing the top directory. It gives everything the access that the top directory has by then. The helper runs it as a [job](../../../docs/decisions/0043-work-on-existing-files.md):

- It opens every entry relative to its directory without following links, and never leaves the filesystem.
- It keeps the owner. A file gets the execute right only where it had one.
- It counts files and errors, can be stopped, and says that stopped work stays half done.
- The form offers a snapshot first, chosen by default. A snapshot is the only way back, because the former permissions are not recorded anywhere else.

The helper writes the ACL through the system calls of the kernel. The package `acl` is not needed; the review of the top directory shows the equivalent `setfacl` command.

## Accounts and groups

The page **Accounts** below **Shares** lists people, their groups and, if Samba is installed, their SMB state. The table of SMB accounts moves there. System accounts stay hidden.

`--accounts` allows `useradd`, `groupadd` and `gpasswd` for names and groups outside the system range. A group below GID 1000, such as `sudo` or `shadow`, is refused, because membership there can mean root. The names follow the rules of the native tools.

Zino does not delete accounts, because their files would then belong to a bare number that the next account may receive. It disables the SMB entry instead.

## Alternatives

- **Only groups and mode 2770**, without ACLs: simpler and enough for one group. It cannot give one group write and another read access, which SMB shares can already express.
- **NFSv4 ACLs** match Windows better, but OpenZFS does not support them on Linux.
- **Calling `setfacl`** needs an optional package, and its recursion leaves the filesystem.
- **`force user` in Samba** makes every file belong to one account. It hides who wrote what and does not help NFS or local programs.
