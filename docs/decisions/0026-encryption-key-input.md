# 0026. Pass encryption passphrases through Apply only

**Status:** Accepted, lifecycle evidence pending

## Context

Creating an encrypted dataset, loading its key and changing it need a passphrase or key file. Plans, logs, history, fixtures and documents must never contain secrets ([AGENTS](../../AGENTS.md#before-touching-host-integration)). The explorer listens on loopback without TLS and is usually reached through an SSH tunnel.

## Decision

Support `keyformat=passphrase` with `keylocation=prompt` and existing `keylocation=file://` keys. A passphrase reaches zfsui only in the Apply form, never in the preview or the stored plan. `serve` keeps it in memory just long enough to send it to the helper over the socket, which writes it to the standard input of one `zfs create`, `zfs load-key` or `zfs change-key`. Neither process logs, stores or returns it. For a key file, use only the dataset's existing `keylocation=file://…`. The operator cannot override it in Apply. The helper pins the configured file without following symlinks, verifies it is a root-owned regular file with mode `0400` or `0600`, and passes a descriptor path to `zfs load-key -L` without reading the contents or changing the stored `keylocation`. Changing the key of a root that uses a key file is refused: `zfs change-key` with a prompt would switch `keylocation` and silently stop unattended unlocking at boot. The operator changes file keys outside zfsui.

Unloading a key unmounts the selected filesystem first and refuses when the filesystem is busy. Loading mounts the selected filesystem afterwards if its native settings allow mounting. Refuse when another dataset uses the same key outside the grant, or when unmounting would take down other mounted datasets. Report partial outcomes without retrying. zfsui does not generate, back up or escrow keys; the preview reminds the operator that losing the key loses the data.

## Alternatives

- Prompting in the helper's terminal keeps the secret out of HTTP, but the browser cannot complete the plan and the helper would wait for input.
- Storing passphrases for unattended loading belongs to systemd credentials and the 0.5 installer, not a foreground session.
- Raw and hex key formats invite secrets in form fields and history; they stay unsupported.

## Consequences

The passphrase crosses the loopback connection or SSH tunnel in the form body and sits briefly in two processes' memory. Any process under the operator's UID can request a key load while the helper runs. Fixtures and guest logs must be checked for the test passphrase.

The [Debian browser run](../../openspec/changes/add-dataset-lifecycle/evidence.md#26--encryption-and-keys) checks for passphrases in plans, results, logs, process arguments, history and reports. Check the evidence again in the lifecycle review.
