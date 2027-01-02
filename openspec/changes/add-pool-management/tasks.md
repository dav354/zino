## 1. Review

- [ ] 1.1 Review the scope, layouts, operations and open questions with the maintainer, together with [ADR 0024](../../../docs/decisions/0024-pool-and-disk-grants.md).
- [x] 1.2 Probe the native contract on Debian as listed in the [design](design.md#probe-the-native-contract-first), including literal sudo matching for `--pool` and `--disk`, and [record the results](design.md#probe-results). SMB shares were not probed.
- [x] 1.3 Repeat the probes on Ubuntu LTS and record differences.
- [ ] 1.4 Decide the [proposed changes](design.md#changes-proposed-after-the-probes) and reconcile the design, specs and ADR 0024. Production changes need approval after that.
- [ ] 1.5 Add an Ubuntu LTS guest to the lab runner.
- [ ] 1.6 Probe user properties of a VDEV on OpenZFS 2.3 and 2.4: setting and reading them on a failed member, and what a replacement, a detach and an export do to them.

## 2. Implementation and acceptance

- [ ] 2.1 Read disks with stable identities and protection reasons without a helper.
- [ ] 2.2 Resolve `--pool` and `--disk` grants at startup and before each write.
- [ ] 2.3 Create pools with the layout comparison, Advanced options and optional hardware checks.
- [ ] 2.4 Import and export pools with consumer checks, and mount the datasets of an imported pool.
- [ ] 2.5 Replace, offline, online, attach, detach, add VDEVs and expand RAIDZ; observe resilver and expansion as tasks.
- [ ] 2.6 Build each preview in the [shared preview module](../../specs/cli-previews/spec.md).
- [ ] 2.7 Exercise each operation, refusal, failure and interruption in the guest, including every attempt against the system disk, a disk outside the grant and a swapped disk under the same by-id path.
- [ ] 2.8 Map every scenario to evidence, review ADR 0024, update operator documentation and request review.
- [ ] 2.9 After merge, archive the change, reconcile baseline specs, including the startup options changed by other changes, and update links.
