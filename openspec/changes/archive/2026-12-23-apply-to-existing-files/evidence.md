# Existing files evidence

Probed on OpenZFS 2.4.4 in a disposable VM first: `zfs rewrite` ends cleanly on SIGTERM, `remount,ro` is refused while a file is open for writing, and `rsync` in checksum mode prints nothing when both sides match. With an NFS server, `zfs mount` and a remount share nothing, unmounting ends the share, and only `zfs share` brings it back.

`tests/vm/capture.py e2e-files` ([steps](../../../../tests/e2e/files.spec.js), [expected commands](../../../../tests/checks/e2e.py)) runs in a Debian 13 guest with OpenZFS 2.3.9. After each step root compares contents, hard links, symbolic links, owners, modes, times, ACLs and attributes with the state before. The other names are fixture tests in [`files.rs`](../../../../crates/zino/tests/files.rs) through the real helper socket.

- **Compression for existing files:** guest, which also checks that the files take less space; `new_compression_can_be_applied_to_existing_files`.
- **Incremental backups:** `a_rewrite_keeps_birth_times_where_the_pool_allows_it` (fixture only). Probed by hand on OpenZFS 2.4.4 in a disposable VM with a file-backed pool: after rewriting 126 MB, the next incremental send had 126 MB without `-P` and 8 KB with it, and the feature became `active`.
- **Older OpenZFS:** unit test of `can_rewrite` (fixture only).
- **Verified copy:** guest; `a_new_record_size_copies_compares_and_swaps` checks every command.
- **Shared dataset:** `a_shared_dataset_is_shared_again` and the command list above (fixture only).
- **Property changed during the work:** `a_property_changed_meanwhile_is_not_lost` (fixture only).
- **Copy fails or differs:** `a_failed_copy_leaves_the_original_writable_in_its_place`, `an_original_that_became_writable_is_not_replaced` and `a_swap_that_cannot_be_undone_says_so` (fixture only).
- **Programs write or read:** guest, with an open writer and a process in the directory.
- **Unsupported dataset:** `work_that_cannot_succeed_is_refused_before_it_starts` (fixture only).
- **Stop:** guest, during the wait for a reader; the browser test on the invented NAS stops a rewrite.
- **Second job:** `work_can_be_stopped_and_only_one_runs_at_a_time` (fixture only).
- **Helper ends during a job:** `a_job_whose_helper_is_gone_has_an_unknown_outcome` (fixture only).
- **Grant:** `a_job_is_told_and_stopped_only_inside_the_grant` (fixture only).
