# Interaction design

Design for someone who knows Debian but might be creating a first dataset. Keep the information density of a storage console and the persistence of the Proxmox task panel. Borrow the idea of guided choices from HexOS, not a separate simplified product. All screens below are design examples, not implemented views.

## One layout, two levels of detail

```text
nas01  /  Storage  /  tank  /  media          Read-only   Last read 14:32
┌───────────────────┬───────────────────────────────────────────────────┐
│ Dashboard         │ tank/media                                        │
│ Storage           │ Summary  Properties  Snapshots  Permissions        │
│   Disks           │                                                   │
│   Pools           │ Property       Value        Source                │
│     tank          │ compression    zstd         Local                 │
│       media       │ atime          off          Inherited from tank   │
│       backup      │ dedup          off          Default               │
│ Sharing           │                                                   │
│ System            │                                                   │
├───────────────────┴───────────────────────────────────────────────────┤
│ Tasks   Logs       Started  Origin     Target     Work      Status    │
│                    14:28    External   tank       Scrub     64%       │
└───────────────────────────────────────────────────────────────────────┘
```

The preview includes the dashboard, storage tree, read-only detail views, demo indicator and [task panel](../openspec/specs/explorer-ui/spec.md#requirement-task-panel). Later sections appear only when supported and authorized. Selecting a resource changes the central tabs, not the global task view. Preserve selection, expanded nodes, sorting and panel size across refreshes. If a target disappears, show what vanished rather than selecting a different disk for the next action.

| Standard                                                    | Advanced                                                                |
| ----------------------------------------------------------- | ----------------------------------------------------------------------- |
| Common properties, recommendations and compact explanations | All supported properties, VDEV layouts and technical detail             |
| Expand command preview and native errors on demand          | Show commands, flags, raw units and errors inline, with secrets removed |
| Reveal less common settings in place                        | Keep advanced sections expanded and recommendations optional            |

Group the full tree into Dashboard, Storage, Sharing, Access Control, Data Protection and System. Pool tabs are Overview, VDEVs, Datasets, Properties, Snapshots, I/O Statistics and History. The contextual toolbar eventually adds Scrub, TRIM, Add VDEV, Create Dataset and Export. Keep Tasks, System Log and ZFS Events in the bottom panel across tabs.

Save the Standard/Advanced preference per user and allow per-dialog overrides. The toggle changes presentation, never authorization. Both views use real ZFS names, the same navigation, dashboard and task panel, property origins and identical warnings. Explain a term alongside it: “Inherited from tank — changes to the parent apply here unless you set a local value.” Do not infer the author from “Local”.

Use searchable, sortable tables, resize handles, keyboard navigation and optional context menus. Provide a visible keyboard-accessible equivalent for double-click editing or right-click actions. Multi-select must list all affected targets before applying a change. Never rely on color alone for health or focus.

## First visit

1. Offer **Existing server**, **Read-only**, **Guided setup** and **Skip setup** when supported. Discovery is not import or adoption. Experienced admins can go straight to the dashboard. Offer **Always show advanced options** without a forced tutorial.
2. Show detected capabilities and explain unavailable controls in place. Use the [source and freshness indicators](../openspec/specs/explorer-ui/spec.md#requirement-visible-source-and-freshness) throughout navigation.
3. For guided setup, ask what the storage is for before offering presets. Show the real values and whether they are inherited. Keep setup progress dismissible: pool, drive health, scrubs, users, sharing, notifications, snapshots, external backup and recovery export. Derive completion from actual state, including manually configured timers.

### Example: four equal data disks

Use deterministic layout recommendations, not an AI model. Offer optional hardware checks. Exclude the OS disk, occupied devices and detected filesystems from automatic selection. Show serial numbers again at destructive confirmation. For four 8 TB disks, compare RAIDZ2 (roughly 16 TB before overhead, any two disks may fail), RAIDZ1 (roughly 24 TB, one failure) and two mirrors (roughly 16 TB, one failure per mirror). Explain why losing both members of one mirror loses the pool. Actual usable space depends on layout and overhead. Keep custom layouts available. Redundancy is not backup.

### Example: share a media dataset

Start with parent, name, purpose, quota, mountpoint, compression, optional sharing and snapshots. Provide presets for photos and documents, media, computer backups, Time Machine, general files, VM storage, archive and custom. Expand to recordsize, atime, sync, dedup, ACL type, xattrs, encryption, reservations, cache policy, logbias, special blocks, metadata and custom properties. Presets propose a diff; they must never silently replace local choices.

The shared-folder flow covers name and location → purpose → users and permissions → protocol → snapshot protection → review. Show no access, read and read/write per user or group, followed by the effective filesystem and protocol checks. Never flatten complex existing ACLs into this simple matrix. Keep them intact in Advanced. On success, present the actual network path and client-specific connection instructions. Do not announce success just because a file was written.

## Review a change

Show current → proposed values, inheritance changes, impacted shares, jobs and consumers, native command or configuration diff, required service reload, risks and what cannot be undone. For destructive work, require typing the exact target. On a stale plan, return to review with the new diff; never reinterpret an old confirmation. Use precise errors: “Media was not exported: tank/media is not mounted. Mount the dataset and retry.” Offer sanitized technical details and a link to the task.

For example, the preview for a media dataset with inherited compression and only two explicit choices is `zfs create -o recordsize=1M -o atime=off tank/media`. Do not add a compression override just because the effective value was displayed. Explain which settings only affect new writes. Offer **Discard**, **Validate** and **Apply**, marking steps as reversible, partially reversible or irreversible.

## Follow work without losing context

In the preview, drag the panel's top edge or focus the separator and press Up or Down. **Collapse** leaves the task connection status visible. **Expand** restores the height within the available space. The tab remembers the layout across navigation and reloads if tab storage is available.

Select **History** for a journal snapshot. The task stream keeps running behind it. To request a newer snapshot, switch to **Tasks** and back to **History**. Collapsing and expanding keeps the same snapshot. Loading another inventory page returns to **Tasks** without reading the journal. **Full history** opens a separate page even without scripts.

Planned: open a row for duration, bytes scanned or sent, rate, ETA, repairs, errors and live logs. Show unknown progress as unknown. Expose pause, resume or cancel only if both operation and policy allow it. A disconnected stream is not a failed scrub: mark the view stale, reconnect and reconcile.

## Color and layout API

The preview already ships System, Light, Dark and 14 built-in palettes with compact or comfortable density, chosen per browser tab. Colors are nine roles (surface, text, muted, border, accent, focus, success, warning, error); System, Light and Dark reach 4.5:1 for text and 3:1 for focus, while the palettes keep their original colors ([ADR 0021](decisions/0021-built-in-palettes.md)). For 0.5, plan versioned TOML themes mapped to allowlisted CSS custom properties, with the built-in palettes as theme files in the same format. Separate surfaces, borders, text and accents from success, warning, error, chart read/write, network RX/TX and storage health tokens. Share tokens with extension widgets; do not allow executable theme code. Preview locally and reject invalid values without losing the last working palette.

Example palette excerpt, not a complete theme:

```toml
[theme]
name = "Gruvbox Dark"
version = 1
mode = "dark"

[colors]
background = "#282828"
text = "#ebdbb2"
accent = "#fe8019"

[charts]
read = "#83a598"
write = "#d3869b"

[storage]
healthy = "#b8bb26"
degraded = "#fabd2f"
faulted = "#fb4934"
offline = "#928374"
```

Add high contrast and a Proxmox-inspired gray/orange palette later. Support Base16/Base24 and Stylix imports. Default to compact with little animation. Remember per-user system/light/dark choice, comfortable through ultra-compact density, font, font size, motion preference, sidebar width and task-panel height. Verify contrast, keyboard focus, zoom and text labels in every mode.
