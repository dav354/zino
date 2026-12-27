# Design

[ADR 0051](../../../docs/decisions/0051-module-parameters.md) holds the grant, the order of the steps and their alternatives.

## Measured

On 2026-12-25 and 26 in disposable virtual machines: Debian 13 (OpenZFS 2.3.9), Ubuntu 26.04 (2.4.1, dracut), Debian 13 with the kernel and ZFS packages of Proxmox VE 9 (2.4.4), and Proxmox VE 9.3 installed on a ZFS mirror with GRUB in legacy BIOS mode. Unless a row names a system, all of them agree.

| Finding                                                                                                                                                                                                                                                       | Consequence                                                                                       |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| 362 parameters on Debian, 368 on the others. All are readable without root; 15 or 12 cannot be changed while the module is loaded.                                                                                                                            | The page needs no helper to read. The mode of the file tells when a change counts.                |
| Files count in the order of their names across all directories. A file in `/etc` hides one with the same name in `/usr/lib`. The last line for a parameter wins.                                                                                              | `zino.conf` wins over the `zfs.conf` that the Proxmox VE installer writes, not over `zz.conf`.    |
| `zfs.NAME=VALUE` on the kernel command line comes after every file.                                                                                                                                                                                           | It counts as a later source.                                                                      |
| A name that the module does not know is ignored with a line in the kernel log.                                                                                                                                                                                | An update of ZFS that drops a parameter does no harm.                                             |
| A value that the module refuses, such as `zfs_txg_timeout=abc` or `spa_slop_shift=99`, stops the whole module from loading.                                                                                                                                   | On a host that boots from ZFS, this is the emergency shell.                                       |
| The running module refused the same numbers.                                                                                                                                                                                                                  | Trying a value first finds what would stop the start.                                             |
| `zfs_arc_max` accepts 1000 bytes or more than the host's memory, and the limit in use (`c_max`) stays as it was. After a limit was set, 0 does not lift it before a restart; writing the former `c_max` and then 0 does.                                      | Compare with `c_max` and `c_min`, not with the parameter.                                         |
| A value with spaces, such as `fixed,1,6 null scale null` for `zio_taskq_read`, works on the running module, and in the file only in double quotes. Without them the module does not load.                                                                     | Zino puts such a value in quotes itself.                                                          |
| `zfs_vdev_raidz_impl`, `zfs_fletcher_4_impl`, `icp_aes_impl` and `icp_gcm_impl` take words such as `sse2` while the module runs, but the same word in a file stops it from loading. All words of the other three selections and every free text in use load.  | A trial does not find these words, so the core lists them.                                        |
| `spa_slop_shift`, `zfs_txg_timeout`, `zfs_arc_max`, `zfs_arc_min`, `zfs_arc_sys_free` and `zfs_dirty_data_max` load with the lowest, the highest and one other number that the running module takes, and all numbers load together with their running values. | No number is known that works only while the module runs.                                         |
| `zfs_arc_max` of 64 MiB is ignored while ZFS runs with a higher automatic minimum, but counts after the module is loaded again: `c_max` is then 64 MiB and `c_min` 32 MiB. The highest 64-bit number is ignored both times.                                   | The warning speaks of the running module.                                                         |
| `zfs_dirty_data_max` shows 0 while ZFS runs, and the default after the module is loaded again with 0.                                                                                                                                                         | The review shows the number asked for.                                                            |
| A selection reads as `cycle [fastest] scalar`, and only one of the words can be written.                                                                                                                                                                      | The running value is the marked word, also for the way back.                                      |
| A failed build leaves the former image in `/boot`: a broken hook on Debian and Proxmox VE, a broken module and a full `/boot` on Ubuntu, where `update-initramfs` calls dracut. All report exit code 1.                                                       | On Debian and Ubuntu nothing has to be repaired.                                                  |
| On Proxmox VE `update-initramfs` also copies the image to each boot partition. With the first one full, it failed there after `/boot` already had the new image, and never reached the second.                                                                | After a failure, restore the file and build again. A second failure is reported as dangerous.     |
| A build takes 11 to 16 seconds for one kernel. `-k VERSION` changes only that image.                                                                                                                                                                          | It is a [job](../../../docs/decisions/0043-work-on-existing-files.md), not an answer to wait for. |
| The new image is written before the old one goes, so `/boot` needs room for one more. Root can also use the blocks that ext4 reserves: with 23 MB available but 93 MB free, a build of 46 MB worked.                                                          | Compare with the free blocks, not with those available to users.                                  |
| The build needs 300 to 400 MB in `/var/tmp` for an image of 46 to 67 MB.                                                                                                                                                                                      | That file system belongs to the check as well.                                                    |
| On a host with another root file system, Ubuntu's image contains the module and `zino.conf`, that of the Proxmox kernel only the file. After a restart both ran with the file on disk, not with an older copy in the image.                                   | There, nothing has to be built.                                                                   |

**Open** until a host with Proxmox VE on a ZFS mirror is available again, with the sections `image`, `space`, `save` and `state` of [`parameters-probe.sh`](../../../tests/vm/parameters-probe.sh):

- The free space that each boot partition needs, and how to read it from one that is not mounted without changing it.
- An older kernel beside the newest: which images and partitions change with `-k`.
- systemd-boot instead of GRUB, and Secure Boot.

Only the section [Boot image](tasks.md) depends on these. ZFS as the root of Debian and Ubuntu waits for the guest in task 3.1.

## What the page reads

| Shown             | Source                                                                                                              |
| ----------------- | ------------------------------------------------------------------------------------------------------------------- |
| Names, running    | `/sys/module/zfs/parameters/`                                                                                       |
| Meaning, type     | `modinfo -p zfs`                                                                                                    |
| Saved and by whom | The files in the `modprobe.d` directories in the order above, then `/proc/cmdline`, compared with `modprobe -D zfs` |
| ARC limits in use | `c_max` and `c_min` in `arcstats`                                                                                   |
| When it counts    | The write bit of the parameter's file                                                                               |
| Boot image        | Whether `/` is ZFS, and whether the images in `/boot` are older than a file that sets a parameter                   |

`modprobe -D zfs` loads nothing, works without root and prints the options that would count, in their order. `modprobe -c` does too, but among 2 to 3 MB of aliases. If Zino's own reading of the files disagrees with it, the page shows the value of `modprobe` without a file, and a change gets a warning. A parameter that is not saved anywhere shows only its running value: the kernel does not tell its default.

## Changing a value

The ARC limits are two fields for a size such as `4G`, in GiB without a unit, or a share of the memory that ZFS sees, such as `50%`; an empty one takes Zino's line away. ZFS knows only bytes, so Zino converts a percentage once, rounded down to whole MiB, when it goes into the draft, and nothing follows a later change of the memory. Every other parameter opens a dialog with one field and the sentence "A wrong value can slow the host down or keep it from starting." Changes collect in a draft on the page, so that several need one build. The page lists the draft, and each change can leave it alone. **Reset** removes Zino's line; the value of another file or the default then counts after a restart. Saving the ARC limits exactly as the form shows them saves those that only run, or that are only saved.

Zino warns in the form and again in the review, and the operator may continue:

- An ARC maximum below 64 MiB, not above the minimum in use or not below the host's memory, or an ARC minimum below 32 MiB or above the maximum in use: ZFS ignores it while it runs. These are the rules of `arc_tuning_update`, which is the same in the sources of OpenZFS 2.3 and 2.4. Only for 64 MiB does the warning also say what follows a restart, because only that was measured.
- A later file or the kernel command line sets the parameter: the saved value will not count after a restart. The warning names that source.
- Zino cannot tell which source wins.

Only a value of the wrong type is refused in the form, because the module would not load with it.

The review shows the difference of the file, a line that it overrides, the running values before and after, what counts only after a restart, and the build with the space it needs and finds. On a host that boots from ZFS it also shows the [way back](#way-back).

## Applying

1. The helper reads everything again as root. Any difference from the review stops here.
2. If `/` is ZFS, it checks that `/boot` and every boot partition have room for one more image, and `/var/tmp` for building it. The size of the present image is only an estimate. If not, it stops and says how much is missing where.
3. It writes each changeable parameter to the running module. If one is refused, the former values return and nothing is saved. An ARC limit that does not come into use is saved, and the result says so.
4. It replaces `/etc/modprobe.d/zino.conf` as a whole, through a second file that `modprobe` ignores, and checks with `modprobe -D zfs` that its lines were read. The result names a source that still wins.
5. If `/` is ZFS, it runs `update-initramfs -u -k` for the newest and for the running kernel, once if they are the same. Images of other kernels keep the former values.
6. If 4 or 5 fails, the former file and values return, and the image is built again.

Steps 3, 4 and 6 run as one unit under the write lock, whatever happens to the request. After 20 seconds the unit starts no further step forward and goes back, so that it ends within the 60 seconds that a stopped helper waits. A single write that blocks is the exception, see [ADR 0051](../../../docs/decisions/0051-module-parameters.md#consequences). `zfs_deadman_failmode` may be such a one, because it takes the lock over all pools. This comes from reading the source of OpenZFS and was not measured.

An ARC limit that was 0 returns in two writes, the former limit in use and then 0, because 0 alone keeps the new one.

The space can still run out between the check and the build, and Zino frees none. If the second build fails too, the result says: "The boot image could not be restored. Do not restart the host before `update-initramfs -u` succeeds." A stopped helper leaves the build running. The page then shows that an image is older than the file and offers to build it.

A parameter that cannot change while the module is loaded has no such trial. Only its type is checked, where `modinfo` names it, and its warning says that a mistake shows at the next start.

**Without `update-initramfs`** on a host that boots from ZFS, Zino saves nothing and says why.

## Way back

Measured on Proxmox VE with `zfs_txg_timeout=abc`. The host stops at `(initramfs)` with "Failed to load ZFS modules". There, with the keyboard layout of the host:

```sh
rm /etc/modprobe.d/zino.conf
modprobe zfs
zpool import -N rpool
exit
```

The host starts normally. The file in the image is only a copy, so remove `/etc/modprobe.d/zino.conf` once more and run `update-initramfs -u`. An older kernel in the boot menu still has the former values. A value that is valid but harmful can be overridden there with `zfs.NAME=VALUE`; that does not help against an invalid one, because the module still reads it.

## Security

A process that may change every parameter can make the host slow, unstable or unable to start, but gets no shell. One parameter is different: `spa_config_path` names a file that the kernel writes as root. Zino shows it, and the helper refuses to change it.

Names come from the running module, and values are printable text without quotes, backslashes, `#` or line breaks; Zino adds the quotes around one with spaces. So a value can never add another option or an `install` line, which `modprobe` would run as root.
