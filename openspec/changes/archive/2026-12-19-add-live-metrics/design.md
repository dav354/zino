# Current metrics, no history store

## Context

The existing [task hub](../../../../crates/zfsui/src/live.rs) samples OpenZFS work. Metrics have a different audience and do not belong in its replay buffer.

## Goals / Non-Goals

Show current observations from the Debian reference guest. No durable samples, host agents, root fallback, user-selected file paths or third-party assets.

## Decisions

- First capture pairs of readings under an unprivileged account in the disposable guest. Candidates: ARC `size` and `c` in `/proc/spl/kstat/zfs/arcstats`, aggregate ticks in `/proc/stat`, `some avg10` in `/proc/pressure/{cpu,memory,io}`, interface RX/TX bytes in `/proc/net/dev` and read/write sectors in `/proc/diskstats`. Bound read size, duration and row count. Verify format, device identity and counter units against guest references before implementation.
- Propose CPU busy as the fraction of total tick deltas excluding idle and I/O wait from busy and avoiding double counting guest ticks. Report PSI as a labeled 10-second percentage. Compute directional bytes/s against monotonic elapsed time for matching devices only. Do not sum partitions with whole disks or stacked devices. Treat a missing baseline, reset, invalid elapsed time or changed identity as unknown. Report valid zero separately.
- Propose `GET /api/v1/metrics` with SSE event `metrics`, a UTC observation time and independent data or sanitized error per source. Send a full sample on subscribe and then every two seconds while watched. Use a single latest-value slot per process. Do not queue intermediate samples, reuse stale baselines after idle, or alter task event IDs. Review the route, cadence and example payload with the guest evidence before coding.
- Use the existing HTTP session checks and expiry handling. The dashboard owns one metrics connection alongside the task stream. Do not add a keepalive. Without scripts, identify the live-only section and leave server-rendered inventory usable. Demo responses come exclusively from synthetic examples.

## Reviewed choices

The [metric sources lab](../../../../tests/vm/README.md#metric-sources-for-02) confirmed every source for an account without supplementary groups. The maintainer chose:

- **Disks:** whole devices listed in `/sys/block` with any I/O since boot and `removable` 0. Partitions are omitted. udev reads every device at boot, so I/O alone kept `fd0` and `sr0`; the maintainer chose to drop removable devices, including USB sticks. zvols (`zd*`) stay, marked as zvols. No totals across devices.
- **Network:** every interface in `/proc/net/dev` except `lo`, whose traffic includes zfsui's own streams and SSH tunnels.
- **Pressure:** `some avg10` for CPU, memory and I/O, and `full avg10` for memory and I/O, as the kernel reports them.
- **Delivery:** `GET /api/v1/metrics`, SSE event `metrics`, a sample on connect and every 2 seconds while a dashboard listens, latest value only.

## Risks / Trade-offs

The extra connection consumes browser capacity. Exercise simultaneous clients and measure idle and active query counts. Kernel fields may be absent or inaccessible. Do not promote a guessed source or permission change if the guest cannot verify it.
