# Threat model of the service

What an attacker gains, and what stops them, when Zino runs as [installed services](INSTALL.md). It assumes that root, the kernel and OpenZFS are sound.

| Attacker                    | Gets                                                                                                                                                                                                      | Limit                                                                                                                                                        |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Somebody in the network     | Nothing without a proxy. Through one, the sign-in page: one guess every two seconds. Others hardly get in meanwhile; who is signed in keeps working                                                       | [Loopback only](decisions/0050-loopback-listener.md); a rate limit in the [proxy](INSTALL.md#https)                                                          |
| Another account on the host | The same sign-in page, past any proxy. It can also collect the session cookie of a browser that opens another port of `127.0.0.1`                                                                         | systemd holds the port; `--origin` keeps the cookie to one HTTPS name                                                                                        |
| Whoever runs the provider   | A session with any role that its groups can have. Whoever takes over an account there gets that of its groups                                                                                             | [Only mapped groups](decisions/0009-oidc-authentication.md#oidc) of one issuer, never a Linux account                                                        |
| A viewer                    | Every page: names, sizes, shares, accounts and the task history                                                                                                                                           | [`serve` refuses](decisions/0031-roles-in-serve.md) every plan and change                                                                                    |
| An administrator            | Everything the helper was granted                                                                                                                                                                         | Membership in `sudo` already means root                                                                                                                      |
| Whoever takes over `serve`  | The rights of an administrator without signing in, under any name in the journal. The passwords and passphrases that people type meanwhile, and every log of the host through the group `systemd-journal` | The grants below. Not the password hashes, not `/etc/default/zino`, no network connection of its own unless a provider needs it; then also the client secret |

The last row decides how much to grant, because a flaw in the web interface would be used there. The review, the typed name before a destruction and the roles all live in `serve` and protect nothing then.

## What each grant gives away

To whoever takes over `serve`:

- **None:** start, pause and stop scrubs and TRIM on every pool, read SMART values, and test passwords as slowly as a browser. Change the theme, the text size and the favorites of any account that may sign in, and nothing else in its home.
- **`--datasets`:** destroy or roll back everything below the named dataset, with its snapshots. Fill the pool, change properties, mountpoints and passphrases, learn file names through comparisons. The named dataset itself cannot be destroyed or rolled back. Snapshots inside the grant are therefore no backup; replicate them to another host.
- **`--shares`:** read and change every file of these datasets, by changing its owner and permissions or by offering it to any machine or to guests. With `setuid` allowed on an export, a client can also leave programs there that run with the rights of any account except root. Together with a local account that can lead to root. It interrupts clients by restarting the NFS server.
- **`--restore`:** put an old file with its former owner and mode next to the original, in every directory of the datasets. An `authorized_keys2` or a file for `sudoers.d` that was removed can so return. Grant it only for datasets that hold no home directories and no system.
- **`--accounts`:** create accounts and groups, and add accounts to every group from GID 1000 on, with access to the files of that group. Groups that mean root, such as `sudo` and `docker`, are refused. Other groups to which you gave such rights are not known to Zino.
- **`--schedules`:** switch the scrub and TRIM timers of every pool and the short and long self-tests of its disks on and off, give them any time, and take pools out of Debian's cron job. For self-tests the helper writes and removes four unit files with fixed contents in `/etc/systemd/system`; they run `smartctl` as root. An attacker can so load all disks at any time, even without a pause, and, worse, end the maintenance unnoticed: damage is then found late or never. The time is the only free text. It is one line of harmless characters that systemd must accept, and ends in files of root whose place and other lines are fixed. No other unit or command can be named. Nothing is deleted but Zino's own unchanged files. Together with `--datasets`, a snapshot policy makes sanoid, as root, take snapshots of a granted dataset and what is below it and delete those with sanoid's names, again and again and also after the grant is gone. `--datasets` alone can already destroy these snapshots, but only one reviewed step at a time.
- **`--pool-upgrade`:** enable every feature that the installed OpenZFS supports on the named pool, which nobody can take back. Another system with an older OpenZFS can then no longer import it, and a host that starts from it may not start again. No data is deleted, and `compatibility` still limits it.
- **`--module-parameters`:** make the host slow, unstable or unable to start, and weaken the protection of the data, for example through parameters for recovery and verification. This holds for every pool. It gives no shell: names come from the running module, values cannot add a line or an option, and `spa_config_path`, which names a file that the kernel writes, is refused.
- **`--smb-users`:** set the SMB password of every account for people and so open each share that this account may use. With Samba's `unix password sync` and a `passwd chat` that fits, the same password then sets the Linux password. While the sync is on, Zino therefore neither sets nor enables the SMB password of an account in a group whose members can become root. This does not cover:
  - accounts that sudoers or polkit name directly, or through a group of your own;
  - a second account with the same number as an administrator;
  - SMB passwords that were set before the sync was turned on or before the account joined such a group;
  - a running `smbd` that has not yet reloaded the changed file;
  - settings that Samba includes only for certain clients, such as `include = /etc/samba/%m.conf`.

  `unix password sync = no` in `[global]` prevents all of this, once `smbd` has loaded it and as long as no included file turns the sync on again. See the [guide](CLI.md#smb-shares).

A grant of the dataset that the host runs from, or of one above it, gives away the host. Zino warns before such a change but refuses nothing.

## What helps

- Grant only datasets that you want to manage in the browser, and `--shares` only if you share them.
- Reach Zino through a tunnel, or through a proxy with HTTPS and a rate limit.
- Run without `--restore`, `--smb-users`, `--accounts`, `--schedules`, `--pool-upgrade` and `--module-parameters` until you need them.
- For the strictest boundary, start `serve` and the helper [by hand](CLI.md#allow-changes) only while you use them.
