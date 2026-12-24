# Sharing design

**Proposed for review.** Ownership follows [ADR 0005](../../../docs/decisions/0005-native-configuration-dropins.md), grants and passwords [ADR 0033](../../../docs/decisions/0033-share-grants-and-smb-passwords.md), placement [UX](../../../docs/UX.md#principles).

## Measured

On 2026-12-24 with two Debian 13 guests, Samba 4.22.11, nfs-utils 2.8.3 and OpenZFS 2.3.9:

| Finding                                                                                                                                                                                                                 | Consequence                                                                                                                               |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| Without a guard, SMB and NFS serve the empty directory below an unmounted dataset. `root preexec` with `mountpoint -q` and the NFS option `mountpoint` refuse it, and both work again after mounting.                   | Every managed share has its guard.                                                                                                        |
| A connected SMB client could still write after its share became read-only, and could still read after its removal, until `smbcontrol smbd close-share`.                                                                 | Apply disconnects the shares it changes or removes.                                                                                       |
| A wrong value in the included file leaves a reload without effect, and the next start of `smbd` fails.                                                                                                                  | Check the whole configuration with the new file before replacing the old one.                                                             |
| `testparm` ends with 0 for an unknown parameter or a missing path.                                                                                                                                                      | Compare what it prints with what was meant.                                                                                               |
| The same share name in two files is merged silently.                                                                                                                                                                    | Refuse a name that exists elsewhere.                                                                                                      |
| `exportfs` cannot check a file without applying it. A faulty line is skipped with exit 1 while the other exports stay.                                                                                                  | Generate only typed values, compare the active exports afterwards, restore on a mismatch.                                                 |
| `exportfs -ra` also activates edits that someone else saved and not yet applied.                                                                                                                                        | The review lists them.                                                                                                                    |
| NFS clients see mounted descendants as empty directories unless `crossmnt` is set.                                                                                                                                      | Offer it as a choice and explain it.                                                                                                      |
| `exportfs -ra` ends with 1 while an exported path is missing.                                                                                                                                                           | Do not destroy a filesystem with a managed share.                                                                                         |
| `smbpasswd -s` accepts an empty password as root and ignores the minimum length. It leaves the Linux password alone, even with `unix password sync`.                                                                    | Zino refuses an empty password and one below the native minimum length.                                                                   |
| `smbpasswd -a` also enables a disabled entry. A password of more than 254 bytes fails; umlauts, spaces and `%` work.                                                                                                    | The review says that the account can sign in again.                                                                                       |
| An open SMB connection survives a disabled entry and a new password.                                                                                                                                                    | The review says so.                                                                                                                       |
| Samba creates files that only their owner may write, whatever the directory allows. `inherit permissions = yes` takes the permissions of the directory instead.                                                         | Every managed SMB share sets it, so that several writers can change the same files.                                                       |
| An include in the middle of `[global]` takes the global lines after it into the last share of the included file. At the end of `smb.conf` it changes nothing else, and its file may be missing.                         | The shown command appends it. Zino refuses shares that would change another section.                                                      |
| With `sharenfs` in use, OpenZFS reloads every export when it unmounts a filesystem: saved ones become active, unsaved ones are dropped.                                                                                 | The active exports can change without Zino, so compare them right before and after applying.                                              |
| Two entries for one path and client: the server ignores one, and `exportfs` ends with 1.                                                                                                                                | Both are shown as a conflict, and Zino never writes the second.                                                                           |
| The exit status of `exportfs -ra` is no evidence: it skips a host name it cannot resolve and ends with 0, and ends with 1 for a missing path although the others load.                                                  | Decide by the active exports alone and name the refused clients.                                                                          |
| `exportfs -ra` fills `etab` also while the server is stopped. `/proc/net/rpc/nfsd` stays as well, but its `th` line then counts 0 threads.                                                                              | Without threads an export is not active, and the review says so.                                                                          |
| Debian's NFS server comes without `/etc/exports.d`.                                                                                                                                                                     | The helper creates it.                                                                                                                    |
| `zfs set setuid=off` works at once on a mounted filesystem, also with open files. Its mounted children show the inherited `off`, but still run setuid programs until they are mounted again.                            | Zino sets both properties on each offered filesystem itself.                                                                              |
| `exportfs -s` without root prints nothing and ends with 0.                                                                                                                                                              | Read `/var/lib/nfs/etab` instead.                                                                                                         |
| On Proxmox VE with Linux 7.0 the NFS server sometimes keeps a filesystem busy without a client or an open file. Ending the export, flushing its caches and `unlock_filesystem` do not help, only restarting the server. | Zino names the NFS server when unloading a key fails, and offers a restart as an action of its own, because that interrupts every client. |
| `testparm -s` and `/var/lib/nfs/etab` are readable without root, Samba accounts and connections are not.                                                                                                                | Only accounts and connections go through the helper.                                                                                      |

## Owned files

`/etc/samba/zino.conf` and `/etc/exports.d/zino.exports`, owned by root with mode `0644`. Both keep working without Zino. Samba reads its file only through `include = /etc/samba/zino.conf` in `smb.conf`. If that line is missing, Zino shows the command that adds it and offers no SMB shares until then; it never edits `smb.conf`.

```ini
[media]
   path = /srv/media
   read only = yes
   valid users = anna ben
   write list = anna
   inherit permissions = yes
   root preexec = /usr/bin/mountpoint -q /srv/media
   root preexec close = yes
```

```text
/srv/media 10.20.0.0/24(rw,sync,root_squash,sec=sys,no_subtree_check,mountpoint)
```

Zino writes each file completely from typed values. If a file contains anything that Zino would not write, it is a conflict: view only until the operator resolves it. Share only a mounted filesystem whose mountpoint OpenZFS manages, without control characters, quotes, backslashes or `%`. Zino does not change mountpoints here; the refusal names the native command.

## Draft and apply

The draft lives in the memory of `serve`, one per host, and ends with it. It holds the wanted changes by path, not a copy of the files: each review plans them against the files as they are then. Setting a share back to what is saved takes it out of the draft.

1. The review shows the difference of each file, the checks, foreign exports that become active too, and who gets disconnected.
2. The helper receives the wanted shares, not file contents. It plans them again from its own reading and refuses if the result differs from the reviewed one. The browser then shows a new review.
3. It checks each path against the grant and the mounted dataset, writes the new file beside the old one and runs `testparm` on a private copy of `smb.conf` that includes it.
4. It replaces the file, reloads the service, disconnects changed shares and compares the effective state.
5. On a mismatch it puts the old file back, reloads again and says which part is active.

SMB and NFS are applied one after the other. If the first fails, the second does not start.

## Grants

```sh
sudo zino helper --datasets tank/media --shares --smb-users
```

`--shares` allows managed shares, disconnecting their users and the owner, group and mode of the shared top directory, and `setuid` and `devices` of an exported filesystem, all only below the dataset grant. `--smb-users` allows SMB entries of existing Linux accounts from UID 1000 up, never root or system accounts. Without them the pages show everything and explain the missing option.

## Alternatives

- **`sharenfs` and `sharesmb`** need no file, but travel with a replicated pool to the next host, are inherited by descendants and allow one set of options for all clients. `zfs mount` does not share again, only `zfs share` does. `sharesmb` gives every account full access under a fixed name, and Linux accepts no options for it. Zino shows both and never duplicates them.
- **Samba's registry** (`net conf`) has a native tool, but hides the shares in a database that no editor and no configuration management sees.
- **A draft on disk** survives a restart, but would be a second place of truth beside the native files.
- **Leaving permissions out** keeps the change smaller. A new filesystem belongs to root, so nobody could write to the first share without a terminal.
