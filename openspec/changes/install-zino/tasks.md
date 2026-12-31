# Tasks

One pull request per section.

## 1. Commands

- [x] 1.1 Helper: `--user NAME` and repeated `--datasets`.
- [x] 1.2 Warn in the review when a change concerns the dataset the host runs from.
- [x] 1.3 Serve: take the listener from systemd and refuse one that is not on loopback.
- [x] 1.4 Serve: `--origin` with a secure cookie.
- [x] 1.5 Save and load the metric history.
- [x] 1.6 Name the service, not only `sudo zino helper`, where the interface says that the helper is missing, and show the Samba command without `sudo`, which Proxmox VE lacks.
- [x] 1.7 Sign-in of Linux accounts through the helper, with the roles Administrator and Viewer.
- [x] 1.8 Name the person in the task history and the journal.
- [x] 1.9 Restore of a single file in the service only with `--restore`, because the rights of `zino` say nothing about the person.

## 2. Package

- [x] 2.1 Measure what the design names as not measured, on all three systems.
- [x] 2.2 Units, the account `zino`, the group `zino-viewer`, `/etc/default/zino` and `debian/`.
- [ ] 2.3 Build the package in the check and release workflows, and install and remove it on the runner, which has systemd.
- [x] 2.4 Refuse update and removal during a long job.

## 3. Proof on Debian 13, Ubuntu 26.04 and the kernel and packages of Proxmox VE 9

- [x] 3.1 Install in a fresh guest, sign in, change a dataset and a share, reboot, sign in again.
- [x] 3.2 Update, downgrade, and an update during a native write.
- [x] 3.3 Remove, reboot, purge: shares still reachable from a second machine, native files unchanged.
- [x] 3.4 Change from a manual run.
- [x] 3.5 Measure idle memory of both services against the [footprint](../../../VISION.md#measure-the-footprint).
- [ ] 3.6 Repeat what works without a slowed disk on an installed Proxmox VE 9.

## 4. Finish

- [x] 4.1 Write the installation guide with proxy example and removal, and shorten the CLI guide and the [planned commands](../../../docs/FEATURES.md#commands-and-configuration).
- [ ] 4.2 Record the evidence, reconcile the baseline specs and archive the change.

## 5. Before external testers

- [ ] 5.1 `SECURITY.md` with the way to report a fault privately, and the threat model checked against every grant of 0.5.
- [ ] 5.2 `systemd-analyze security` for both units in the guests, with a reason for each open point.
- [ ] 5.3 Rewrite the README to show only what works. Merge or delete documents that repeat specs.
- [ ] 5.4 Install, upgrade, use and remove the package on an installed Proxmox VE 9 and on arm64.
- [ ] 5.5 Restart and purge with every kind of schedule on all three systems, once with the clock set forward.
- [ ] 5.6 A tester outside the project follows the published instructions.
