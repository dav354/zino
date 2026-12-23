# Write path design

Behavior stays the same unless a scenario says otherwise. Each step below is one independently checkable commit or a small group of them.

## Helper protocol and grants

Follow [ADR 0028](../../../../docs/decisions/0028-internal-helper-protocol.md) and [ADR 0029](../../../../docs/decisions/0029-helper-grant-set.md). A response is `{read_only, reason?, payload}` with `payload` one of `none`, `observed`, `scopes`, `created`, `rows`, `comparison`, `restore_review` or `restored`. A dataset request is `{version, grant?, op}`; `scope` carries no grant, every other operation exactly one. `Listen` holds a `Grants` set instead of one optional dataset grant. `scope` answers the list of grants and `serve` picks the narrowest one covering the dataset.

## One module per operation

Each dataset operation implements one trait:

- `resources()` lists every dataset or snapshot name the request touches, or refuses a malformed request;
- `pool()` states what the target pool must allow: nothing for reads, otherwise writability plus feature flags and property values to check;
- `write()` says whether the operation takes the write lock;
- `run()` performs the operation's own inspection, the native command and the readback.

One dispatcher refuses read-only mode, checks the named grant against the set, checks each resource against the subtree, rechecks the grant identity, runs the pool checks and only then calls `run()`. A new operation adds one variant to `DatasetOp` and one module. Snapshots now pass the same pool check as every other write.

## Long-running writes

Follow [ADR 0030](../../../../docs/decisions/0030-native-writes-run-to-completion.md) and [ADR 0035](../../../../docs/decisions/0035-writes-survive-helper-restart.md). `host::write` runs every native write without a timeout, output pipes or a kill on drop, in its own process group, and reports only success. Native reads keep the 10-second timeout. `serve` in the helper spawns one task per connection, bounded by a semaphore. A write takes a non-blocking `flock` on `/run/zino/write.lock` and is refused as `busy` if another write holds it. The native command inherits that lock. `Root::zfs` and `Root::zpool` require the lock as an argument, so no write can run without it. The log callback becomes shared. `serve` waits up to 120 seconds for a write and reports an unknown outcome after that. A comparison whose native reading times out is refused as `timed_out`.

## Restore permission check

The socket reads the peer's UID, GID and supplementary groups with `SO_PEERCRED` and `SO_PEERGROUPS` and passes them to restore preview and restore. The file module checks write and search permission on the target directory descriptor with `faccessat2(AT_EACCESS | AT_EMPTY_PATH)` in a scoped thread that first sets its supplementary groups, file-system GID and file-system UID through raw system calls. Raw calls change only that thread; glibc's wrappers would change every thread. If the groups already match the process, as in tests, the thread skips `setgroups`. Changing the file-system UID from 0 drops the file capabilities for that thread. The check runs at preview, before staging and before publishing. A refusal is `target_not_writable`.

## Plan service and messages

`crate::workflow` knows neither HTML nor any kind of resource. It owns the session-bound plan store and one `apply`, which rechecks a plan, sends it to the helper once and returns a typed result. Each kind of resource implements the `Change` trait in its own module; maintenance and datasets do today, shares and schedules can follow. The web handlers obtain a `WriteSession` through an Axum extractor, call the service and render the result.

User-facing text for the browser and the terminal lives in `crate::messages`, keyed by a `Problem`: a helper reason with the operation kind, or a `serve` condition such as an expired, missing or unconfirmed plan. Each problem has a stable code, rendered as `data-reason` on the problem paragraph. Tests assert on the code and status; a few tests keep checking the wording that matters, such as "Nothing ran".

## Secrets

`Passphrase` and the request buffers on both sides overwrite their bytes with volatile writes before release, like the PAM binding. The socket carries the passphrase as hex, because the JSON decoder would resolve escapes in a buffer it does not wipe. This limits how long a passphrase stays in freed memory; it is not a guarantee against core dumps or swap.

## Tests

- **Restore path:** make the ZFS mount check injectable and test symlinks, `..`, existing destinations, setuid sources, deadlines, a replaced target directory and the write check on a temporary directory.
- **Property tests:** use `proptest` as a development dependency for dataset and snapshot names, restore names, mountinfo unescaping, the destroy dry run, `zfs diff` parsing and pool listings. The invariants are that parsing never panics and that accepted input never contains a forbidden component. Development dependencies need no ADR; `proptest` is the most widely used Rust property-testing crate and stays out of the binary.
- **Mutation testing:** run `cargo mutants` on `change/` and `helper/`, add tests for surviving mutants that represent a missing check, and record the remaining ones with a reason.
- **Markers:** replace prose assertions with `data-reason` and status, split long scenario scripts into named cases, and build the fake root with a builder.
- **Coverage:** `just cov` sets `LLVM_COV` and `LLVM_PROFDATA` from the shell's LLVM, matching `rustc`.

## Risks

The protocol and handler changes touch most tests. Keep each step green and behavior-preserving, and land behavior changes as separate `fix` commits with their own tests. The Debian guest run verifies the restore permission check across accounts, which local tests cannot do without root.
