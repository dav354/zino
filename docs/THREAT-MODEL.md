# Threat model of the service

What an attacker gains, and what stops them, when Zino runs as [installed services](INSTALL.md). It assumes that root, the kernel and OpenZFS are sound.

| Attacker                    | Gets                                                                                                                                                                                                      | Limit                                                                                                |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| Somebody in the network     | Nothing without a proxy. Through one, the sign-in page: one guess every two seconds, and others hardly get in meanwhile                                                                                   | [Loopback only](decisions/0050-loopback-listener.md); a rate limit in the [proxy](INSTALL.md#https)  |
| Another account on the host | The same sign-in page, past any proxy. It can also collect the session cookie of a browser that opens another port of `127.0.0.1`                                                                         | systemd holds the port; `--origin` keeps the cookie to one HTTPS name                                |
| A viewer                    | Every page: names, sizes, shares, accounts and the task history                                                                                                                                           | [`serve` refuses](decisions/0031-roles-in-serve.md) every plan and change                            |
| An administrator            | Everything the helper was granted                                                                                                                                                                         | Membership in `sudo` already means root                                                              |
| Whoever takes over `serve`  | The rights of an administrator without signing in, under any name in the journal. The passwords and passphrases that people type meanwhile, and every log of the host through the group `systemd-journal` | The grants below. Not the password hashes, not `/etc/default/zino`, no network connection of its own |

The last row decides how much to grant, because a flaw in the web interface would be used there. The review, the typed name before a destruction and the roles all live in `serve` and protect nothing then.

## What each grant gives away

To whoever takes over `serve`:

- **None:** start, pause and stop scrubs and TRIM on every pool, read SMART values, and test passwords as slowly as a browser.
- **`--datasets`:** destroy or roll back everything below the named dataset, with its snapshots. Fill the pool, change properties, mountpoints and passphrases, learn file names through comparisons. The named dataset itself cannot be destroyed or rolled back. Snapshots inside the grant are therefore no backup; replicate them to another host.
- **`--shares`:** read and change every file of these datasets, by changing its owner and permissions or by offering it to any machine or to guests. With `setuid` allowed on an export, a client can also leave programs there that run with the rights of any account except root. Together with a local account that can lead to root. It interrupts clients by restarting the NFS server.
- **`--restore`:** put an old file with its former owner and mode next to the original, in every directory of the datasets. An `authorized_keys2` or a file for `sudoers.d` that was removed can so return. Grant it only for datasets that hold no home directories and no system.
- **`--accounts`:** create accounts and groups, and add accounts to every group from GID 1000 on, with access to the files of that group. Groups that mean root, such as `sudo` and `docker`, are refused. Other groups to which you gave such rights are not known to Zino.
- **`--smb-users`:** _open: what a new SMB password can change besides Samba's own database is still being measured._

A grant of the dataset that the host runs from, or of one above it, gives away the host. Zino warns before such a change but refuses nothing.

## What helps

- Grant only datasets that you want to manage in the browser, and `--shares` only if you share them.
- Reach Zino through a tunnel, or through a proxy with HTTPS and a rate limit.
- Run without `--restore`, `--smb-users` and `--accounts` until you need them.
- For the strictest boundary, start `serve` and the helper [by hand](CLI.md#allow-changes) only while you use them.
