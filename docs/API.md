# HTTP API of the preview

Read-only JSON and server-sent events in `serve`, with the browser's session cookie. Without a valid session every route answers 401. A stable versioned API with tokens follows in [0.7](../ROADMAP.md#07--stable-api-and-monitoring-integrations). The socket of the helper is internal and never an API.

| Route                                 | Content                                                                                                     |
| ------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `GET /api/v1/pools`                   | Pool summary                                                                                                |
| `GET /api/v1/inventory`               | Versions, pools and datasets ([contract](../openspec/specs/explorer-ui/spec.md#scenario-partial-inventory)) |
| `GET /api/v1/tasks`                   | Current tasks and recent changes                                                                            |
| `GET /api/v1/schedules`               | What maintains pools by itself                                                                              |
| `GET /api/v1/events`                  | Task changes as SSE                                                                                         |
| `GET /api/v1/history`                 | Recent journal entries                                                                                      |
| `GET /api/v1/metrics`                 | Host load as SSE                                                                                            |
| `GET /api/v1/metrics/history/{range}` | Averages and peaks                                                                                          |
| `GET /api/v1/temperatures`            | Known temperatures and SMART findings of disks                                                              |

A section holds `data` or a sanitized `error` such as `denied`. No stream extends the session; the visible task panel does that with `POST /api/v1/keepalive`.

## Tasks

`GET /api/v1/tasks` returns `tasks`, `operations`, `observed_at`, `epoch`, `error` and `pool_errors`. `operations` holds the last 100 changes made through Zino with account, target, times, a `note`, the `outcome` `running`, `completed`, `failed`, `cancelled` or `unknown`, and in `native` the `lines` that a failed command wrote, `cut` if there were more; a restart clears them. `pool_errors` names each pool whose status alone was unreadable; its last known tasks stay, marked `stale`. A task ID identifies native work. TRIM has one entry per pool, so separate runs during downtime look like one.

`GET /api/v1/history` returns `history.data` or `history.error`, from up to 200 recent journal records per source in time order.

On `GET /api/v1/events`, replace the whole list on `snapshot`, upsert by `id` on `task` and `operation`, delete by `id` on `removed`, and update `error` and `pool_errors` on `status`. Send the last SSE ID as `Last-Event-ID` when reconnecting. The server keeps 64 changes in memory; an unknown position, a restart or a slow client gets a new snapshot. The stream is for display, not a durable queue for automation.

## Schedules

`GET /api/v1/schedules` returns `schedules`, `gaps` and `observed_at`: the timers, cron jobs and tools that maintain pools by themselves, whoever set them up.

- `work` is `scrub`, `trim`, `snapshots`, `pruning`, `short_self_test`, `long_self_test`, or `self_tests` for a line of smartd with any of them. `target` names a pool, a dataset with `recursive`, which is `null` if unclear, all `datasets` `without` some, `disks`, or one `disk` by its name below `/dev/disk/by-id`. `source` is a systemd `timer` or a `file`.
- `last` and `next` are `null` where nothing tells them. For a job of cron, `last` is what the pool records, whoever started it. `missing` marks a pool, dataset or disk that is not there.
- `state` is `running`, `succeeded`, `failed`, `paused`, `cancelled`, `found_errors` with their number in `errors`, `late`, `overdue` if a snapshot that was due an hour ago is missing, `replaced` if another dataset has the name now, `skipped`, `waiting` for one that has never run, or `stopped` for an enabled timer that does not run. Without evidence it says why: `forgotten` after a restart, `unproven` if a later scan replaced the result in the pool, `no_journal`, `no_record` for cron, `no_proof` for sanoid without a policy of Zino and `in_disk_log` for self-tests, whose unit only starts them. `failed_in_log` says that the log of the disk reports a failed test of that kind.
- `gaps` names what could not be read. Then schedules may be missing. The error `pending` means that the host took too long and the last reading is shown.

## Metrics

`GET /api/v1/metrics` sends an event `metrics` on connect and every 2 seconds. Each is a complete sample without an ID; missed samples are not replayed.

- `observed_at` and the sections `arc`, `memory`, `cpu`, `pressure.cpu`, `pressure.memory`, `pressure.io`, `network` and `disks`. Pressure values are the kernel's 10-second averages in percent.
- Rates in bytes per second and `busy_percent` are `null` until two comparable readings exist, for example after a counter reset or a replaced device.
- `network` omits `lo`. `disks` lists whole, non-removable devices with I/O since boot. `hardware` is `false` for virtual devices such as zvols and bridges.
- `now` holds one number per charted series: `cpu` in percent, `arc` and `other` in bytes of memory, `disk_read`, `disk_write`, `net_receive` and `net_send` in bytes per second, and `busy:<disk>` in percent. The four rates also exist per device, such as `disk_read:sda`. A series without a reading is missing.

`GET /api/v1/metrics/history/{range}` with `hour`, `six_hours`, `day`, `week` or `month` returns 120 averages and peaks per series; add `?devices` for all disks and interfaces, or `?devices=sda,sdb` for some. They end at `end`, in seconds since the epoch, and are `step_seconds` apart; `null` marks a gap. `mean` covers all samples in the range, or is `null` without any. `since` is the time of the first reading ([ADR 0037](decisions/0037-metric-history.md)).

`GET /api/v1/temperatures` returns `celsius` by pool and disk GUID, from readings of the last ten minutes. It starts none, but waits for the end of one that a page [started](decisions/0041-smart-through-the-helper.md). `findings` names the GUIDs of those disks that SMART speaks against, as text. A disk that sleeps or reports nothing is left out.
