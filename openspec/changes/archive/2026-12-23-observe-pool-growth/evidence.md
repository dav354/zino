# Pool growth evidence

The status output comes from OpenZFS 2.4.4 on a disposable Proxmox VE 9.3 guest with file-backed devices; `raidz_expand_max_reflow_bytes` held the expansion still for the running state. No browser scenario runs an expansion in a guest.

- **Running and finished expansion, waiting for a resilver:** `a_raidz_expansion_is_a_task_beside_the_scrub`. The waiting state is the running capture with one field changed.
- **Existing checkpoint:** `a_checkpoint_is_a_fact_of_the_pool` for the reading, `data_errors_offer_a_scrub_of_the_damaged_files` for both pages. The probe showed that `zpool attach` fails with `checkpoint exists`, and `zpool checkpoint` during an expansion.
- **Healthy pool with damaged files:** `data_errors_offer_a_scrub_of_the_damaged_files`.
