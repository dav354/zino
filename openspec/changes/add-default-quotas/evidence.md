# Default quotas evidence

- **Limit every user:** `default_quotas_limit_users_and_groups_of_a_filesystem` (fixture) sets, shows and clears both through the web routes and the helper, leaves a child alone and refuses to inherit. The invented NAS answers like the probe on OpenZFS 2.4.4: no source, 0 when unset.
- **Older OpenZFS:** `tests/vm/capture.py e2e-datasets` shows the page of a Debian 13 guest with OpenZFS 2.3.9 without them and applies all other property changes there. A direct request is refused in `datasets/property.rs` (fixture).

No guest set a default quota through the browser, because the lab guest has OpenZFS 2.3.9.
