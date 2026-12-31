//! What an upgrade of a pool would do.

/// Why Zino cannot tell what an upgrade of this pool would do.
pub(crate) fn unusable(file: &str) -> String {
    format!(
        "The property `compatibility` names {file}, but `zpool` finds no usable file with this name. `zpool upgrade` would fail."
    )
}
