# Guest lab design

## Why Python

The guest image already contains Python for cloud-init, so guest code needs no build. Rust would need a second toolchain step for the guest and would tempt us to check zfsui with its own parsers. The checks must stay independent of the product code.

## Structure

| Path                      | Role                                                                        |
| ------------------------- | --------------------------------------------------------------------------- |
| `tests/vm/capture.py`     | Host runner: image, seed, QEMU, Playwright, report                          |
| `tests/vm/guest/`         | Guest side of the browser scenarios: shared harness, one class per scenario |
| `tests/vm/*-guest.sh`     | Native probes                                                               |
| `tests/checks/`           | One module per report, shared by live runs and saved fixtures               |
| `tests/fixtures/check.py` | Checks the saved fixtures and that broken observations are rejected         |

A check is a named `with expect("…")` block of plain asserts. A failed assert, a missing key and a malformed value all fail under that name and show the line and the value. Commands are fixed strings split into arguments, never passed to a shell.

The guest reports which harness steps Playwright never named. That replaces the third copy of the step list. The exact order of storage writes is still compared.

## Prepared image

Boot the pinned Debian image once, install every package the scenarios need, remove the cloud-init state and keep the disk under `~/.cache/zfsui-lab`. The file name contains a hash of the Debian image and of the preparation script, so a change to either builds a new image. A run never writes to it. `--rebuild-image` picks up newer packages on purpose.

The ZFS module must not load at boot, because the scenarios set module parameters and test the state before it is loaded.

## Independent browser scenarios

One guest ran 64 steps in a fixed order, so an early failure hid everything after it. Six scenarios now start from their own guest: explorer, maintenance, datasets, lifecycle, keys and interruption. Each prepares its own storage and has its own list of allowed writes.

They all need zfsui, which takes minutes to compile. A second image layer on top of the prepared one holds the build. Its name hashes the crates, the lockfile and the build script, so a changed test or document does not rebuild it.
