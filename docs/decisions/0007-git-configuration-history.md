# 0007. Keep optional configuration history in Git

**Status:** Proposed

## Context

Operators need to compare a working setup with the current one and include changes made outside zfsui. They must not depend on remote availability or confuse configuration recovery with data backup.

## Decision

Use the system Git CLI when history is enabled. Version an allowlist of normalized, sanitized configuration and topology snapshots locally. Record known actors after verified changes; compare on startup and periodically for external edits. Allow tags and optional asynchronous pushes to a private remote. Restore selected settings through a new reviewed plan, never by checking out files over the live system.

## Alternatives

Tracking all of `/etc` risks irreversible disclosure through Git history. An event log alone cannot reconstruct the previous values. A remote-only repository makes local administration depend on a network service.

## Consequences

Prove redaction before the first commit and test offline remote, full disk, missed events and concurrent edits. Keep keys, account databases and secret recovery separate. A deleted dataset's contents are not recoverable from a diff. Use the existing SSH setup and keep Git optional. Reconsider `gix` or `git2` only if a concrete limitation justifies replacing the CLI.
