# 0025. Compare snapshots and restore files through the helper

**Status:** Accepted, lifecycle evidence pending; amended by [ADR 0031](0031-roles-in-serve.md) for the managed service

## Context

The 0.3 exit criterion is a restored test file with verified contents. `zfs diff` needs privileges the foreground account usually lacks, and files in `.zfs/snapshot` keep their original owners and modes. Until now the helper ran only fixed `zpool` and `zfs` commands; it never opened files or returned file names. Restoring a file as root by path is exposed to symlinks, renames and races with other users of the dataset.

## Decision

Within a `--datasets` grant, the helper may:

- run `zfs diff -H` between two snapshots of one dataset, or between a snapshot and its live dataset, and return a bounded, sanitized list of changes. OpenZFS may create a temporary snapshot for a live comparison;
- copy one regular file from a snapshot of a granted, mounted filesystem to a new name in the same directory of the live filesystem, never replacing an existing entry, then compare the contents of source and copy.

Resolve every path from the dataset's mountpoint with `openat2`. Enter `.zfs/snapshot/NAME` with `RESOLVE_BENEATH` and `RESOLVE_NO_SYMLINKS`, check that it is a separate ZFS mount, then resolve below it and in the live dataset with `RESOLVE_NO_XDEV` as well; the [probe](../../tests/vm/README.md#dataset-lifecycle-for-03) showed that a snapshot is its own mount. Copy into an unnamed file (`O_TMPFILE`) in the live target directory. Read back the content before publishing with `linkat`, which fails if the name already exists. Refuse filesystems without support for this path; never copy directly into a visible destination. Publish only into a directory where the requesting account could create the file itself: before staging and again before publishing, check write and search permission on the target directory with the peer's UID, GID and supplementary groups from the socket, in a short-lived thread whose file-system credentials are switched to the peer. Keep the owner, group, mode and modification time, but no other attributes. Refuse sources with setuid or setgid bits rather than copying privileged executables. Bound file size and diff output. The browser sends names, never paths outside the dataset. Directory restore, overwriting in place and copying across datasets are not part of this decision.

## Alternatives

- Asking the operator to copy files with `cp` from `.zfs/snapshot` keeps the helper smaller but does not meet the exit criterion for operators without access to the file.
- Rolling back the dataset restores the file but discards newer data; it is offered separately with its own confirmation.
- `zfs allow diff` would delegate the comparison persistently, outside the foreground deployment's ownership boundary.

## Consequences

The helper reads file names and contents as root. Anyone under the operator's UID can therefore list changed names and copy any file of a snapshot within the granted subtree while it runs. The copy keeps its original owner and mode, so a file with a meaningful name, such as an old `authorized_keys2` or a `sudoers.d` entry, could restore revoked access. The write check limits this to directories the account could already change; it does not hide snapshot contents from the account. The copy can fill the dataset, so the preview shows the size and available space. Extended attributes, ACLs and sparse regions are not preserved and the preview says so.

Reconsider this decision unless the [dataset lifecycle change](../../openspec/changes/add-dataset-lifecycle/design.md) delivers guest evidence for path resolution, refused symlinks and mount crossings, existing targets and verified contents.
