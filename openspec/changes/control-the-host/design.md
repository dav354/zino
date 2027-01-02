# Design

## Review of a restart

**Restart** and **Shut down** on the **Host** page open a review. Each line is **certain**, **expected** or **unknown**. The table holds what is expected, not what is measured: the probe in the [tasks](tasks.md) comes first and corrects it.

| Line                 | Certain                                                                          | Expected or unknown                                              |
| -------------------- | -------------------------------------------------------------------------------- | ---------------------------------------------------------------- |
| Pools                | A pool with `cachefile=none` is not imported by the cache                        | The others are expected, if a unit that imports them is enabled  |
| Locked datasets      | Those that ask for a passphrase stay locked, with every share on them            | A key in a file: unknown, unless a unit that loads it is enabled |
| Mounts               | What is mounted by hand against its properties does not come back                | –                                                                |
| Kernel               | An installed kernel without a ZFS module                                         | Which kernel starts                                              |
| Module parameters    | Saved values that begin to count                                                 | –                                                                |
| Services             | Samba, NFS, ZFS units and timers that run now but are not enabled                | –                                                                |
| Exports              | Active ones that no file has                                                     | –                                                                |
| Work and connections | Scrub continues, a resilver starts again, a self-test ends, who is connected now | Work of other programs is unknown and not listed                 |

Lines that lose something come first. Everything else is folded into one sentence such as "3 pools and 41 datasets are expected back".

Without the grant `--power` the review ends with `systemctl reboot` to copy. With it, the operator types the name of the host. A native write or a job of Zino on files is no line of the table: it refuses the restart until it has ended.
