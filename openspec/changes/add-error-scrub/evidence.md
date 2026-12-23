# Error scrub evidence

- **Pool with data errors:** `tests/vm/capture.py e2e-maintenance` damages a pool in a Debian 13 guest, starts the error scrub through the browser and finds the command in the pool history. `data_errors_offer_a_scrub_of_the_damaged_files` (fixture) covers the page and the preview.
- **Nothing to check:** `only_a_damaged_pool_takes_an_error_scrub` (fixture) covers the helper's refusals, `damaged_files_are_scrubbed_only_beside_no_other_scan` the states of other scans. The guest shows no control on a clean pool.
- The probe on OpenZFS 2.4.4 started, paused, resumed and stopped an error scrub. The number of listed errors changed while it ran, so plans compare only whether errors exist.
