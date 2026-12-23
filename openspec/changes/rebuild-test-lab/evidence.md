# Guest lab evidence

Recorded on 2026-12-22 on an 8-core x86_64 host that also ran other builds and guests, so times are rough. Guest: Debian 13, kernel `6.12.122+deb13-amd64`, OpenZFS 2.3.9.

## Port to Python

- The Python checks accept every saved fixture and reject the eight broken observations of the former jq test.
- 5,000 random changes to the `tasks`, `metrics`, `helper`, `datasets` and `lifecycle` fixtures went through both versions. Python rejected everything jq rejected, except two cases with a stray character after the last line of `/proc/net/dev`, which no check reads. Python also rejected 51 changes jq accepted, for example a report without the `sudo-narrow-forge` refusal.
- `lifecycle` passed with the new runner before the prepared image existed.
- The shell version of `e2e` could not serve as a reference. It failed on the same commit because the browser test signed in two clients at once, which `serve` refuses since `5675d83`. After that fix, the restore test failed because the guest's directory belonged to root and ADR 0025 now requires the operator to have write access. Both were outdated tests. The list of expected writes, properties and log entries was carried over unchanged.

## Prepared image

| Scenario    | From the prepared image |
| ----------- | ----------------------- |
| `datasets`  | 22 s                    |
| `lifecycle` | 34 s                    |
| `metrics`   | 34 s                    |
| `helper`    | 41 s                    |
| `zfs`       | 49 s                    |
| `tasks`     | 179 s                   |
| `pam`       | 203 s, with a build     |
| `e2e`       | 588 s, with a build     |

- All eight scenarios passed. `e2e` ran all 21 browser tests and every harness step while another end-to-end guest used port 18080.
- Of the `e2e` run, 6.6 minutes are browser steps and about 2.5 minutes compile zfsui. Only splitting it will make it much faster.
- Changing the preparation script built a new image without further action.
- One earlier run reported a change below `/etc/systemd/system/timers.target.wants`. It did not recur after the image masked Debian's automatic package updates; the cause was not traced further.
- `metrics` first missed the virtual floppy drive because it now runs seconds after boot. It waits for the drive.

## Independent scenarios

Recorded on 2026-12-23 in a container with KVM on a 12-core Proxmox VE host, two guests at a time. All 13 scenarios passed in one run, with 26 browser tests.

| Scenario    | Time  | Browser scenario   | Time  |
| ----------- | ----- | ------------------ | ----- |
| `datasets`  | 13 s  | `e2e-interruption` | 28 s  |
| `zfs`       | 13 s  | `e2e-keys`         | 35 s  |
| `lifecycle` | 18 s  | `e2e-datasets`     | 39 s  |
| `metrics`   | 20 s  | `e2e-lifecycle`    | 49 s  |
| `helper`    | 25 s  | `e2e-maintenance`  | 106 s |
| `pam`       | 40 s  | `e2e-explorer`     | 172 s |
| `tasks`     | 156 s |                    |       |

- `e2e-interruption` carries over the shell harness steps that stop the helper during a write with Ctrl-C, a closed terminal and SIGKILL.
- The first run on this host failed in two places. Chromium crashed because the container had no font configuration; installing `fontconfig` and a font fixed it. `tasks` read a unit while it was still deactivating, because the probe only waited until it was no longer active. It now waits until the unit has stopped.

## Not covered

An interrupted image build, a guest script started on another machine and withheld secrets were not provoked.
