# Tasks

One pull request per section.

## 1. Commands

- [x] 1.1 Helper: `--user NAME` and repeated `--datasets`.
- [x] 1.2 Warn in the review when a change concerns the dataset the host runs from.
- [ ] 1.3 Serve: take the listener from systemd and refuse one that is not on loopback.
- [ ] 1.4 Serve: `--origin` with a secure cookie.
- [ ] 1.5 Save and load the metric history.
- [ ] 1.6 Name the service, not only `sudo zino helper`, where the interface says that the helper is missing, and show the Samba command without `sudo`, which Proxmox VE lacks.
- [x] 1.7 Sign-in of Linux accounts through the helper, with the roles Administrator and Viewer.
- [x] 1.8 Name the person in the task history and the journal.
- [ ] 1.9 Restore of a single file in the service: today the helper asks whether its peer may write the target, which says nothing about `zino`.

## 2. Package

- [ ] 2.1 Measure what the design names as not measured, on all three systems.
- [ ] 2.2 Units, the account `zino`, the group `zino-viewer`, `/etc/default/zino` and `debian/`.
- [ ] 2.3 Build the package in the check and release workflows, and install and remove it on the runner, which has systemd.
- [ ] 2.4 Refuse update and removal during a long job.

## 3. Proof on Debian 13, Ubuntu 26.04 and Proxmox VE 9

- [ ] 3.1 Install in a fresh guest, sign in, change a dataset and a share, reboot, sign in again.
- [ ] 3.2 Update, downgrade, and an update during a native write.
- [ ] 3.3 Remove, reboot, purge: shares still reachable from a second machine, native files unchanged.
- [ ] 3.4 Change from a manual run.
- [ ] 3.5 Measure idle memory of both services against the [footprint](../../../VISION.md#measure-the-footprint).

## 4. Finish

- [ ] 4.1 Write the installation guide with proxy example and removal, and shorten the CLI guide and the [planned commands](../../../docs/FEATURES.md#commands-and-installation).
- [ ] 4.2 Record the evidence, reconcile the baseline specs and archive the change.
