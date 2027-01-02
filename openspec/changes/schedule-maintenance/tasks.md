# Tasks

One pull request per section.

## 1. Read

- [x] 1.1 Measure the native schedules on Ubuntu 26.04 and with the packages of Proxmox VE 9.
- [x] 1.2 Read timers, cron job, properties, the packaged sanoid file, `zfs-auto-snapshot` and `smartd`, with fixtures from all three systems.
- [x] 1.3 The entry **Schedules**, the section on the pool page and the tab on datasets, view-only, also in the API.

## 2. Scrub and TRIM

- [x] 2.1 The grant `--schedules`: it allows no other operation, and a viewer reaches none of it. Its cost for every pool in the threat model.
- [x] 2.2 Pool timers, and moving a pool from cron and back, with a failure and a kill after each step.
- [x] 2.3 What a stamp of earlier use does when a timer is switched on, in a guest and in the review.
- [x] 2.4 Free times: checked by systemd in the page and again as root, in one drop-in per pool and job, with a failure and a kill after each step.

## 3. Self-tests

- [x] 3.1 The four units, hardened as far as `smartctl` tolerates it, reviewed before the first commit that writes them.
- [x] 3.2 A missing disk, results from the disk's log, many disks within the time of the helper, and a kill between the steps.
- [x] 3.3 Short and long as two schedules with free times, with a failure and a kill after each step, a purged package and a restart.
- [ ] 3.4 Start a test of an NVMe and of a SAS disk under the hardening of the units. This needs real disks: those of QEMU have no self-tests.

## 4. Snapshots

- [ ] 4.0 Measure a guest with 150 datasets and 10,000 snapshots: which readings and writes reach the 4 MiB limit, and how long pages take. Decide between scoped readings and a larger limit, because a policy can create that many ([open decision](../../../ROADMAP.md#open-decisions)).
- [x] 4.1 Read the calls with names in sanoid's source. Settle which names a policy allows, and what a child with another name does that somebody creates later.
- [x] 4.2 Measure whether `sanoid --readonly` works for an account without rights, and what sanoid does after a rename or with another pool of the same name.
- [x] 4.3 Write, check and replace the configuration, units and timer. Name sanoid as `Suggests`: a recommended package could leave together with Zino through `apt autoremove`.
- [x] 4.4 Preview with every existing snapshot that falls under the policy, and confirmation of a lowered count.
- [x] 4.5 Read Zino's own sanoid file. Overdue snapshots, missing datasets, a changed GUID, and the policy in the review for destroying a dataset.

## 5. Proof

Sections 2 to 4 each bring their part of the scenario `e2e-schedules` on all three systems, with the failure paths, a purged package, a restart and a moved clock.

- [ ] 5.1 Run `tests/vm/schedules-probe.sh` on an installed Proxmox VE, then delete it.

## 6. Finish

- [ ] 6.1 Document the grant in the CLI guide, and the files, what goes on after removal and how to end it in the installation guide.
- [ ] 6.2 Record the evidence, reconcile the baseline specs and archive the change.
