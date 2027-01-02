# 0052. Settings of Zino in two TOML files

**Status:** Accepted; used by [Configure Zino with files](../../openspec/changes/configure-with-files/proposal.md)

## Context

The theme lives in the store of each browser. It does not follow a person to another browser, no backup contains it, and nobody can set a default for a host. More such settings are wanted: the size of the text and favorite module parameters. The port and the grants stand in `/etc/default/zino`, which systemd reads.

`serve` runs as the account `zino` ([ADR 0049](0049-service-account-and-grants.md)). It can neither write to `/etc` nor open the home of a person. The helper can take the identity of a person in one thread, as it does to [restore files](0025-file-access-in-snapshots.md).

## Decision

- Two files with the same format: `/etc/zino/config.toml` holds the defaults of the host, `~/.config/zino/config.toml` the choices of one person. Each key counts by itself and the file of the person wins. A list replaces the list of the host.
- They hold only settings of Zino. Pools, shares, schedules and parameters stay in ZFS, Samba, NFS and systemd, which remain the only truth about them. The port and the grants stay in `/etc/default/zino`: systemd needs the port before Zino runs, and a file that a person can write must never extend a grant.
- Zino only reads the file of the host. The settings page writes the file of the person, through the helper, in a thread with the user, groups and rights of that person and no others. A fixed path below the home from the account database is all that a request can reach. The operation needs no grant and is open to viewers, because it changes nothing that the person could not change in a shell.
- A write changes one key and keeps comments, order and unknown keys. It replaces the file in one step and refuses if the file changed since it was read.
- People from an identity provider ([ADR 0009](0009-oidc-authentication.md#oidc)) have no home. `serve` keeps one file for each below `/var/lib/zino/people/`, with the same format and the same rules for a write. Its name is a SHA-256 over issuer and subject, each with its length in front, so a new name or e-mail changes nothing. The file holds only settings, never a role. `serve` writes it without the helper and follows no link.
- At most 1000 such files, so with 64 KiB each a provider with many accounts takes no more than 64 MiB. Whoever comes later keeps the defaults of the host, and the page says why.
- An unknown key, a value of the wrong type or a file that cannot be read never stops Zino. The setting falls back to the next file, and the settings page says which line does not count.
- The browser stores nothing. The page arrives with the settings already applied. The sign-in page knows no person and uses the defaults of the host.
- Use `toml_edit`, which reads TOML and writes it back with comments.

## Alternatives

- **A database of Zino** or files below `/var/lib/zino` need no access to a home, but no editor, backup or dotfiles repository of the operator knows them.
- **Only `/etc/zino/config.toml`** has one theme for everybody and must be writable from the web.
- **The browser store** stays as it is today, with the disadvantages above.
- **SQLite** for people without an account would bring C code and migrations for three values.
- **A link from an identity to a Linux account** would use its home, but an administrator would have to keep that mapping.
- **`toml` with `serde`** loses comments and order when it writes.

## Consequences

One new production dependency. An account without a home, or with one on a filesystem that is not mounted, gets the defaults of the host and cannot save. The helper reads a file that a person controls: it does so with the rights of that person, up to 64 KiB, and takes only known keys with known values from it. A `serve` that was taken over could change the theme of any account that may sign in, and nothing else in its home.

The file of a person who disappeared at the provider stays, because Zino does not hear of it. Its name does not tell whose it was, but the settings page of each person shows theirs. `apt purge` removes all of them. Without a state directory, as in a run by hand, people from a provider cannot save.
