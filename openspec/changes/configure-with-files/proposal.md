# Configure Zino with files

**Status: approved on 2026-12-30.** It builds on [ADR 0052](../../../docs/decisions/0052-configuration-files.md).

## Why

The theme is kept by each browser. It is gone in another one, no backup has it, and a host has no default. Favorites and the size of the text would have the same problem.

## What Changes

- **Two files**: `/etc/zino/config.toml` with the defaults of the host, `~/.config/zino/config.toml` with the choices of a person.
- **Settings page**: theme and text size, saved in the file of the person. Each setting says which file it comes from.
- **Favorite module parameters**: a star at each parameter, and the marked ones in a block above the full list.
- **Nothing in the browser any more.**

```toml
[appearance]
theme = "nord"
text_size = "large"

[host]
favorites = ["zfs_arc_max", "zfs_txg_timeout"]
```

Not in this change: overrides in `config.d/`, own themes, notifications, the export of a JSON Schema, and the width of the tree or the height of the task panel.

## Capabilities

### New Capabilities

- `configuration`: [Files, precedence and what the page saves](specs/configuration/spec.md).

### Modified Capabilities

- `write-helper`: [Settings of the person who asks](specs/write-helper/spec.md).

## Impact

A new helper operation, the dependency `toml_edit` and a theme that the server renders. The theme chosen in a browser before is not taken over and has to be chosen once more. See the [tasks](tasks.md).
