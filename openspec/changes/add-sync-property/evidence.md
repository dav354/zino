# Synchronous writes evidence

- `every_way_to_disable_sync_carries_the_warning` (fixture) covers all three scenarios through the web routes: set, inherited, together with another property, in a creation, the values without a warning and a refused one.
- `only_canonical_values_are_accepted` covers the helper's own check of the value.
- `tests/vm/capture.py e2e-datasets` set `sync=disabled` through the browser in a Debian 13 guest, saw the warning and compared the result with root's reading and the pool history.
- The native probes set, inherited and refused `sync` on a filesystem and a volume with OpenZFS 2.3.9 on Debian 13, 2.4.1 on Ubuntu 26.04 and 2.4.4 on Proxmox VE 9.3.

No crash was provoked, so the loss that the warning describes was not reproduced.
