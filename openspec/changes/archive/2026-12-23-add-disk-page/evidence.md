# Disk page evidence

- **A disk with unreadable sectors:** `a_disk_page_shows_its_verdict_and_never_wakes_a_disk` (fixture shaped like `smartctl` 7.5).
- **No SMART data:** the same test for a sleeping and a faulted disk. `only_what_the_disk_reports_is_kept` in `smart.rs` covers a virtual disk without SMART data.
- **A sleeping disk:** the same fixture answers with the status 3 that `-n standby,3` asks for. No disk was put to sleep for a test.
- **Not a member, read-only helper:** `smart_data_is_read_for_open_members_only`.

`tests/vm/capture.py e2e-maintenance` reads an emulated SATA disk and an emulated NVMe drive through the helper in a Debian 13 guest and compares the page with `smartctl` run as root. No real disk was read through Zino.
