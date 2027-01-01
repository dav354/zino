# Interaction design

Design for someone who knows Debian but may be creating a first dataset. Keep the density of a storage console and the persistent task panel of Proxmox VE. Take guided choices from HexOS, not a separate simplified product. The [interface spec](../openspec/specs/explorer-ui/spec.md) describes what is built: tree on the left, tabs and actions in the center, tasks at the bottom.

## Principles

- Use real ZFS names and explain them in place: “Inherited from tank. Changes to the parent apply here unless you set a local value.” Never infer an author from “Local”.
- Show common properties first and reveal the rest in place. A setting may choose whether all supported properties are listed; it never changes authorization or warnings.
- Selecting a resource changes the center, not the tasks. Keep selection, open nodes, sorting and sizes across refreshes. If a target disappears, say so instead of selecting another disk for the next action.
- Every double-click or right-click action has a visible equivalent for the keyboard. A selection of several targets lists all of them before a change. Color alone never carries health or focus.
- A section appears only when the host supports it and the account may use it. Unavailable actions stay in place with their reason.
- Name the cause and the way out: “Media was not exported: tank/media is not mounted. Mount the dataset and retry.” Offer sanitized details and a link to the task.

The [navigation change](../openspec/changes/improve-navigation/proposal.md) keeps the tree as the default. Use the button next to Zino for more room, or the arrows in a dataset path to switch branches. `/` finds storage and host pages. Choose **Also search** for other listings; only the current page supplies snapshot names. Open links in a browser tab for a second view.

What concerns one object sits at that object. The foot of the tree holds the views across all of them, which stay visible below a long tree: Shares, Accounts, Schedules and Host. An entry appears once its feature exists and its native packages are installed. Settings come last and hold only what belongs to Zino.

| Feature                              | At the object                                   | In the tree | Milestone |
| ------------------------------------ | ----------------------------------------------- | ----------- | --------- |
| Samba and NFS shares                 | Dataset, tab Sharing                            | Shares      | 0.4       |
| Accounts, groups and permissions     | Dataset, tab Sharing, and Accounts              | Accounts    | 0.4       |
| Scrub, snapshot and SMART schedules  | Dataset, tab Schedules; pool page for pool jobs | Schedules   | 0.5       |
| Services, logs and module parameters | –                                               | Host        | 0.5       |
| Replacing a disk                     | Disk page and context menu                      | –           | 0.6       |
| Creating and importing a pool        | Dashboard beside the pools, and context menu    | –           | 0.6       |

Saved but unapplied changes to network files stay visible above every page, with their number and the ways to review, apply or discard them. A pool gains views for I/O statistics and history, and the bottom panel gains the system log and ZFS events.

## Review a change

Show current and proposed values, changed inheritance, affected shares, jobs and consumers, the native command or file diff, reloads, risks and what cannot be undone. Mark steps as reversible, partly reversible or irreversible, and say which settings affect only new writes. A destructive step needs the exact name typed. A stale plan returns to the review with the new differences; an old confirmation is never reinterpreted.

Never set a value only because it was displayed: with inherited compression and two choices the command is `zfs create -o recordsize=1M -o atime=off tank/media`.

## Follow work without losing context

Planned: open a task for duration, bytes, rate, remaining time, repairs, errors and live logs. Unknown progress stays unknown. A lost stream is not a failed scrub: mark the view stale, reconnect and read again.

## First visit

Planned for 0.5.

1. Offer **Existing server**, **Read-only**, **Guided setup** and **Skip setup** where supported. Discovery is neither import nor adoption. Experienced administrators go straight to the dashboard and can choose **Always show advanced options**.
2. Show the detected capabilities and explain unavailable controls in place.
3. Ask what the storage is for before offering presets, and show the real values and their origin. Progress is dismissible and covers pool, disk health, scrubs, users, sharing, notifications, snapshots, external backup and recovery export. Derive it from the actual state, including timers someone else configured.

### Example: four equal data disks

Recommend layouts by fixed rules, not with an AI model. Leave out the system disk, disks in use and detected filesystems, and show serial numbers again at the confirmation. For four 8 TB disks compare RAIDZ2 (about 16 TB, any two may fail), RAIDZ1 (about 24 TB, one may fail) and two mirrors (about 16 TB, one per mirror; losing both disks of one mirror loses the pool). Usable space is lower. Custom layouts stay possible. Redundancy is not a backup.

### Example: share a media dataset

Ask for name and location, purpose, users and permissions, protocol, snapshot protection, then review. Presets cover photos and documents, media, computer backups, Time Machine, general files, VM storage, archive and custom. They propose a diff and never replace local choices silently. Advanced adds properties such as ACL type, xattrs, cache policy, `logbias`, special blocks and custom ones.

Show no access, read, or read and write per user or group, followed by the effective filesystem and protocol checks. Never flatten complex ACLs into this matrix; keep them intact in Advanced. At the end give the actual network path and instructions per client. A written file alone is no success.

## Color and layout API

System, Light, Dark and 14 palettes are built in ([ADR 0021](decisions/0021-built-in-palettes.md)). For 0.7, plan versioned TOML themes with a name, a version, a mode and allowlisted color tokens. Separate surface, text and focus from status, chart read and write, network and storage health. Extension widgets share the tokens. A theme never runs code. Preview locally, and reject invalid values without losing the last working palette. A gray and orange palette in the style of Proxmox may follow.

Stay compact with little animation. Remember appearance, font, font size, motion, sidebar width and panel height per user. Verify contrast, focus, zoom and text labels in every mode.
