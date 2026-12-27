# 0049. Let the helper verify Linux accounts and keep grants in one root-owned file

**Status:** Accepted; used by [Install Zino](../../openspec/changes/install-zino/proposal.md)

## Context

A process without rights can check only the password of its own account ([ADR 0013](0013-foreground-login.md)). [ADR 0031](0031-roles-in-serve.md) runs the managed service as `zino`, and [ADR 0009](0009-oidc-authentication.md) separates that account from the person signing in. Proxmox VE and Cockpit let people sign in with the Linux accounts they already have. A fresh Proxmox VE has no account except root.

## Decision

- The package creates the system account `zino` with the shell `nologin` and without a password. `serve` runs as it. Nobody signs in as it.
- Every Linux account can try to sign in. The helper verifies the password through PAM, because it is the one part that runs as root. It answers with a verdict and the role, never with anything else about the account.
- `root` and members of the group `sudo` are administrators and may do everything the helper was granted. Members of `zino-viewer` may only look. Everybody else is refused like a wrong password. The groups are read again at each sign-in.
- Only a helper that root started with `--user` for an account without a login shell verifies passwords. An account without a login shell also tells `serve` that it is the service.
- `/etc/default/zino` holds the options of both commands. systemd reads it, so Zino needs no configuration format until OIDC needs one.
- The helper refuses no grant and no operation because it concerns the running system. The operator may break their own server; the review warns plainly.
- Removing or purging the package keeps the account, so its number is not reused.

## Alternatives

- **Sign in as `zino` with a password of its own** needs no new privileged code. All administrators would share one password, nobody could only look, and the journal would never name a person.
- **The operator's own account runs `serve`**, through a unit per person. Any program of that person could use the grants at any time without a password, also with the interface closed. Proxmox VE would need a new account anyway.
- **A third process only for passwords** keeps PAM modules out of the helper. Both would run as root, so it separates little and adds a socket and a unit.
- **`unix_chkpwd` or the group `shadow` for `serve`** would give the web process access to password hashes.
- **An option of `serve` for the service** says the same as its account, and could contradict it.
- **No sign-in besides OIDC** needs an identity provider in every home network.
- **A drop-in for the unit** instead of the file repeats the whole command and hides later changes to it.
- **TOML now** needs a parser and a schema for two lines.
- **Grants in the interface** would let the web process decide its own rights.
- **Refuse the running system** protects from an accident, but takes a decision that belongs to the operator, and rules out `rpool` on a host with a single pool.

## Consequences

PAM modules now run inside the helper, and the helper takes one more kind of untrusted input; the [design](../../openspec/changes/install-zino/design.md#sign-in) lists the limits. A taken-over `serve` sees the passwords that people type while it is taken over, and may claim any name in the journal. It cannot read password hashes, and testing passwords is as slow for it as for a browser. An administrator of Zino needs the group `sudo`, which already means root on the host. Without the helper nobody can sign in, so a missing grant does not stop it ([ADR 0023](0023-dataset-write-scope.md)). The web unit can use `NoNewPrivileges`. A changed grant needs a restart of the helper, a changed group a new sign-in.
