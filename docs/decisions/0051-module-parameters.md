# 0051. Change module parameters through a grant of their own

**Status:** Accepted; used by [Edit module parameters](../../openspec/changes/edit-module-parameters/proposal.md)

## Context

ZFS module parameters belong to the host, not to a pool or dataset. They are saved in `/etc/modprobe.d/`, and a host that boots from ZFS reads them from its boot image. One value that the module refuses keeps such a host from starting. No existing grant covers any of this.

## Decision

- Add the helper option `--module-parameters`. It stands alone, because no dataset limits what a parameter affects.
- The helper tries each changeable value on the running module first. The module refuses there most of what it would refuse at the start. The file changes only after every trial has passed.
- Zino warns and never blocks a choice: a risky value, an ARC limit that the running module ignores or a later source that wins is named in the review, and the operator may continue. It refuses only what cannot work or was not reviewed: a value that the module rejects, a boot image that does not fit, a file changed by hand and a stale review.
- It writes only `/etc/modprobe.d/zino.conf` ([ADR 0005](0005-native-configuration-dropins.md)), as a whole.
- If `/` is ZFS, it first checks the free space of `/boot`, of every boot partition and of `/var/tmp`, where the image is put together. Too little stops the change before anything is written, because a full boot partition can also make the way back fail.
- It then runs `update-initramfs -u` for the newest and the running kernel only. Proxmox VE hooks its boot partitions into that command, and Ubuntu puts dracut behind it, so there is no code per system.
- If a step fails, the former file and values return and the image is built again. If that fails too, the result warns against a restart.
- Every parameter can be changed, with a warning. A value is refused if ZFS would not load with it: the running module takes `zfs_vdev_raidz_impl=sse2`, but learns that word only after its start, so the saved word would keep every pool away. The core holds the words that a guest loaded ZFS with and those that kept it from loading, for the page and for the helper. The form names the refused ones. Any other word or text gets a warning in the review that nobody has tried it. Free text that cannot change while the module is loaded is refused, because nothing would try its value. `spa_config_path` is never changed. It names a file that the kernel writes as root, so a web process that was taken over could overwrite system files through it. Zino shows it and the helper refuses it.

## Alternatives

- **Saving first and trying after the restart** needs no write to the running module, but the mistake shows when the host does not start.
- **Building the images of all kernels** keeps them equal, but takes the older ones away as a way back.
- **Leaving the build to the operator** is less privileged code. A forgotten build shows a saved value that never counts, or hides an invalid one until some later update.
- **`proxmox-boot-tool refresh` as a separate step** repeats what the hook of `update-initramfs` does.
- **The kernel command line** needs no image, but differs per boot loader and has no file that belongs to Zino alone.
- **A list of harmless parameters** changes with each OpenZFS release. The maintainer wants all of them, with a warning. The list of words says only whether ZFS loads, not whether a value is wise.
- **Refusing what looks wrong**, such as a value that another file overrides, protects from a useless change, but the maintainer decided that Zino informs and the operator decides.
- **Including this in `--datasets`** would silently extend existing sudoers rules.

## Consequences

A process of the account can slow the host down or keep it from starting while such a helper runs. A valid value can still be harmful; the trial does not find that. A number that cannot change while the module is loaded is only compared with its type, where `modinfo` names it.

A write that blocks inside the kernel cannot be interrupted. A stopped helper waits 60 seconds for its answers. If systemd kills it after 90 seconds, some running values can be the new ones while the file still has the former ones. The page then shows both. A child process of its own would survive the stop, but would be another entry point as root, for a case that needs a hanging pool and a stop at the same moment.

After a change, older kernels run with the former values until something else rebuilds their images.
