# Install Zino as a service

For Debian 13, Ubuntu 26.04 and Proxmox VE 9. To try Zino without installing anything, see the [command line guide](CLI.md).

Download the package for your architecture from the [releases](https://github.com/dav354/zino/releases) and install it as root:

```sh
apt install ./zino_VERSION_amd64.deb
```

Two services start now and at every boot: `zino`, the web interface under an account without rights, and `zino-helper`, which runs as root, checks passwords and makes the changes you allow. ZFS, Samba and the NFS server are only suggested, never installed or replaced.

## Open it

Zino listens on `127.0.0.1:8080` only. From another computer, open a tunnel and then `http://localhost:8080`:

```sh
ssh -L 8080:127.0.0.1:8080 HOST
```

Sign in with a Linux account of the host and its password. `root` and members of `sudo` may do everything the helper may. Members of `zino-viewer` only look: `usermod -aG zino-viewer NAME`. Everybody else is refused. An account without a login shell, such as `nologin`, never gets the rights of `sudo` here.

## Allow changes

At first Zino only starts and stops scrubs and TRIM. `/etc/default/zino` names what else it may change:

```sh
HELPER_OPTIONS=--datasets tank/media --datasets "backup/my data" --shares
```

Then run `systemctl restart zino-helper`. The options are those of the [helper](CLI.md#allow-changes); the [threat model](THREAT-MODEL.md#what-each-grant-gives-away) says what each of them gives away.

With a wrong option the helper stops, and until that is corrected nobody can sign in. Who is signed in still sees everything. A granted dataset that is missing holds up nothing else: the helper takes it up once it is there, without a restart. `systemctl status zino-helper` shows both.

## HTTPS

A reverse proxy on the same host can offer Zino in your network. Name its address in `/etc/default/zino` and run `systemctl restart zino`:

```sh
SERVE_OPTIONS=--origin https://nas.example.org
```

With Caddy:

```text
nas.example.org {
    reverse_proxy 127.0.0.1:8080
}
```

nginx can also limit how often one address tries to sign in. Zino checks one password at a time, so somebody who keeps guessing keeps others out:

```nginx
map $request_method $sign_in {
    default "";
    POST $binary_remote_addr;
}
limit_req_zone $sign_in zone=zino:1m rate=6r/m;

server {
    listen 443 ssl;
    server_name nas.example.org;
    ssl_certificate /etc/ssl/nas.pem;
    ssl_certificate_key /etc/ssl/nas.key;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
    }
    location = /login {
        limit_req zone=zino burst=3 nodelay;
        limit_req_status 429;
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
    }
}
```

The proxy must pass on the `Host` header unchanged. On a host with accounts you do not trust, always open Zino through such an address ([why](decisions/0050-loopback-listener.md#consequences)).

## Update and remove

Install a newer or older package the same way. Settings stay, and a native command that runs goes on. If a change is running, the update can wait up to a minute for it, and nobody can sign in meanwhile. While Zino copies or rewrites the files of a dataset, the package refuses to be updated or removed. After an update that broke off, install the package again: until then it can be that nobody can sign in, but nothing is lost.

`apt remove zino` keeps the settings, the metric history and the [memory of former pools and disks](decisions/0061-remember-what-was-here.md), `apt purge zino` deletes them. Pools, datasets, shares and accounts stay as they are in either case, and so does the account `zino`, so that nobody else gets its number.

Timers for scrub and TRIM go on, because they belong to OpenZFS and systemd. `systemctl disable --now zfs-scrub-monthly@tank.timer` ends one. A pool that Zino took out of Debian's cron job stays out of it, also after an import on another host, until `zfs inherit org.debian:periodic-scrub tank`. For TRIM the property is `org.debian:periodic-trim`.

### What stays in effect

These files are read without Zino, and `apt purge` leaves them too. Delete one to end what it does.

| File                          | What it does                 | After deleting it                                                                                                      |
| ----------------------------- | ---------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `/etc/exports.d/zino.exports` | NFS exports                  | `exportfs -ra` ends them                                                                                               |
| `/etc/nfs.conf.d/zino.conf`   | Settings of the NFS server   | `systemctl restart nfs-server`                                                                                         |
| `/etc/samba/zino.conf`        | SMB shares                   | First delete the line `include = /etc/samba/zino.conf` from `/etc/samba/smb.conf`, then `smbcontrol all reload-config` |
| `/etc/modprobe.d/zino.conf`   | Parameters of the ZFS module | The former values count after a restart                                                                                |

## When something does not work

`runuser -u zino -- zino support` prints what a [bug report](CLI.md#report-a-problem) needs, without the names of your host.

## When ZFS does not start

A saved parameter with which the module does not load leaves the host without its pools after a restart. Delete `/etc/modprobe.d/zino.conf` and restart once more, or load ZFS by hand:

```sh
rm /etc/modprobe.d/zino.conf
modprobe zfs
zpool import -a
```

Zino saves no parameter on a host that starts from ZFS itself. If the file got into its boot image in another way, the start stops at `(initramfs)` with "Failed to load ZFS modules". There, with the keyboard layout of the host and the name of its pool in place of `rpool`:

```sh
rm /etc/modprobe.d/zino.conf
modprobe zfs
zpool import -N rpool
exit
```

The host then starts. The file in the image is only a copy, so delete `/etc/modprobe.d/zino.conf` once more and run `update-initramfs -u`.

## After a run started by hand

Stop `serve` and the helper, delete `/usr/local/bin/zino` and its sudoers rule, install the package and copy the options of the helper to `/etc/default/zino`. If an old `serve --port 8080` still holds the port, `systemctl status zino.socket` says so, and Zino starts by itself once the port is free.
