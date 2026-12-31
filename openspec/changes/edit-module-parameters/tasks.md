# Tasks

One pull request per section.

## 1. Read

- [x] 1.1 Measure loading, running values and images on Ubuntu 26.04 and with the Proxmox VE kernel.
- [x] 1.2 Read parameters, their sources and the limits in use in the core, with fixtures of all three systems.
- [x] 1.3 The Host page with ARC limits, search and sources, also without a helper.

## 2. Change

- [x] 2.1 The grant `--module-parameters`, the checks as root and the trial on the running module.
- [x] 2.2 Zino's file, with undo.
- [x] 2.3 Draft, forms and review, with browser tests. A host with ZFS as `/` only shows the parameters until section 3.
- [x] 2.4 Fuzz the parser of the files and add both helper requests to the fuzz target.

## 3. Boot image

- [ ] 3.1 Answer what the design leaves open on an installed Proxmox VE, then delete `tests/vm/parameters-probe.sh`. Add a guest that boots from ZFS to the lab: Debian 13 on a disk of its own, made inside the prepared guest.
- [ ] 3.2 The check of the free space, the build as a job, its undo and the state of the image on the page.

## 4. Proof

- [ ] 4.1 Debian 13, Ubuntu 26.04 and Proxmox VE 9: change, restart, reset, a later file, a change by hand, an ignored ARC limit.
- [ ] 4.2 The guest that boots from ZFS: values count after a restart, a failed build, a failed second build, a stopped helper.
- [ ] 4.3 Proxmox VE installed on a ZFS mirror: the same with a full boot partition, once with GRUB and once with systemd-boot.
- [ ] 4.4 The way back from an invalid value on both.
- [ ] 4.5 After Zino is removed, the file and its values stay.

## 5. Finish

- [ ] 5.1 Add the way back to the CLI guide, record the evidence, reconcile the baseline specs and archive the change.
