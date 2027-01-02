# Tasks

One pull request per section.

## 1. Read

- [ ] 1.1 Services, clock, name and network from all three systems, with fixtures.
- [ ] 1.2 The page and the logs.

## 2. Services

- [ ] 2.1 The list, the grant and the four actions.

## 3. Probe a restart

- [ ] 3.1 On Debian 13, Ubuntu 26.04 and Proxmox VE 9: which units import pools and load keys, with cache and with scan; `cachefile=none`; a key in a file; a dataset mounted by hand.
- [ ] 3.2 How a kernel without the module shows with DKMS and with a packaged module.
- [ ] 3.3 `systemctl reboot` as root without a terminal while a lock is held, and from the sandbox of the helper unit, which has no `CAP_SYS_BOOT`.
- [ ] 3.4 Correct the table of the [design](design.md) and the specs before the code.

## 4. Review and restart

- [ ] 4.1 The findings as pure functions over the readings, with fixtures from the probe.
- [ ] 4.2 The page with the native command. Useful on its own.
- [ ] 4.3 The grant `--power` and its operation. Threat model and `/etc/default/zino`.

## 5. Clock and name

- [ ] 5.1 Each with its grant.

## 6. Finish

- [ ] 6.1 Guest scenarios with a service that fails, a client that is connected, and a real restart whose result is compared with each line of the review.
- [ ] 6.2 Record the evidence, reconcile the baseline specs and archive the change.
