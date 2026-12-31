//! Creation presets propose form values; only the operator's final choices reach the helper.

use super::files::shown;
use super::{
    Refusal, Refused, Work, missing, mountpoint, read_failed, refuse, source, unsupported,
};
use zino_core::change::{
    Create, DEFAULT_VOLBLOCKSIZE, Setting, Target, check_free, check_path, valid_component,
};
use zino_core::dataset::{self, DatasetKind, valid_name};
use zino_core::format;
use zino_core::query::{Query, Runner};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub values: &'static [(Setting, &'static str)],
    /// Only volume presets propose a block size.
    pub block_size: Option<u64>,
}

pub(crate) const PRESETS: [Preset; 5] = [
    Preset {
        id: "general",
        label: "General",
        values: &[],
        block_size: None,
    },
    Preset {
        id: "media",
        label: "Media",
        values: &[(Setting::Atime, "off"), (Setting::Recordsize, "1048576")],
        block_size: None,
    },
    Preset {
        id: "documents",
        label: "Documents",
        values: &[],
        block_size: None,
    },
    Preset {
        id: "backups",
        label: "Backups",
        values: &[(Setting::Compression, "zstd")],
        block_size: None,
    },
    Preset {
        id: "vm",
        label: "VM volume",
        values: &[],
        block_size: Some(DEFAULT_VOLBLOCKSIZE),
    },
];

/// The first field that does not work, with what it takes.
fn wrong(plan: &Create) -> Option<String> {
    let parent = format!("{}/", plan.parent.name);
    let name = plan.name.strip_prefix(&parent).unwrap_or(&plan.name);
    if name.is_empty() {
        return Some("Enter a name.".into());
    }
    if !valid_component(name) {
        return Some(format!(
            "Name: {name:?} does not work. Use letters, digits, spaces and _-.: without a slash."
        ));
    }
    if !valid_name(&plan.name) {
        return Some("Name: together with the parent it is longer than 255 characters.".into());
    }
    if let Some(volume) = plan.volume {
        let block = volume.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE);
        if !block.is_power_of_two() || !(512..=128 << 10).contains(&block) {
            return Some("volblocksize must be a power of two from 512 to 128K.".into());
        }
        if volume.size == 0 || !volume.size.is_multiple_of(block) {
            let block = format::size(block);
            return Some(format!(
                "Volume size: it must be a multiple of the block size, {block}."
            ));
        }
    }
    let volume = plan.volume.is_some();
    let foreign = |(setting, _): &&(Setting, String)| !setting.applies(volume);
    if let Some((setting, _)) = plan.properties.iter().find(foreign) {
        let kind = if volume { "volume" } else { "filesystem" };
        return Some(format!(
            "{}: a {kind} does not have this property.",
            setting.name()
        ));
    }
    let mut chosen = plan.properties.iter();
    let (none, _) = chosen.find(|(_, value)| value == "none")?;
    Some(format!("{}: leave it empty for none.", none.name()))
}

/// Complete `draft`, which names its parent without a GUID and inherits nothing yet.
pub(crate) async fn create(
    runner: &impl Runner,
    draft: Create,
    preset: Preset,
) -> Result<Work, Refusal> {
    let listed = dataset::list(runner.run(Query::DatasetList).await.capture())
        .map_err(|e| read_failed("datasets", e))?;
    let parent = draft.parent.name.as_str();
    let dataset = listed.get(parent).ok_or_else(|| missing(parent))?;
    let (volume, encrypted) = (draft.volume, draft.encrypted);
    let properties = draft
        .properties
        .iter()
        .map(|(setting, value)| match setting.canonical(value) {
            Some(value) => Ok((*setting, value)),
            None => Err(refuse(Refused::Invalid, unsupported(*setting, value))),
        })
        .collect::<Result<_, _>>()?;
    let mut plan = Create {
        parent: Target {
            name: parent.into(),
            guid: dataset.guid.to_string(),
        },
        properties,
        inherited: Vec::new(),
        ..draft.clone()
    };
    if encrypted && volume.is_some() {
        return Err(refuse(
            Refused::Invalid,
            "Only new filesystems can have a new encryption key. Nothing was planned.".into(),
        ));
    }
    if let Some(path) = &plan.mountpoint {
        check_path(path)
            .and_then(|()| check_free(&listed, path, &[]))
            .map_err(mountpoint::blocked)?;
    }
    if let Some(wrong) = wrong(&plan) {
        return Err(refuse(Refused::Invalid, wrong));
    }
    if preset.block_size.is_some() != volume.is_some() || !plan.well_formed() {
        return Err(refuse(
            Refused::Invalid,
            "These values do not fit together.".into(),
        ));
    }
    let conflict = |problem| refuse(Refused::Conflict, problem);
    if !matches!(dataset.kind, DatasetKind::Filesystem { .. }) {
        return Err(conflict("A volume cannot have children.".into()));
    }
    if listed.contains_key(&plan.name) {
        return Err(conflict(format!(
            "Already exists: {}. Nothing was planned.",
            plan.name
        )));
    }
    let properties = dataset::properties(
        runner.run(Query::DatasetProperties).await.capture(),
        Some(&listed),
    )
    .map_err(|e| read_failed("encryption state", e))?;
    if !properties[parent].unlocked() {
        return Err(conflict(
            "The parent is locked or its key status is unknown.".into(),
        ));
    }
    let values = dataset::settable(
        runner
            .run(Query::SettableOf(plan.parent.name.clone()))
            .await
            .capture(),
    )
    .map_err(|e| read_failed("dataset properties", e))?;
    plan.inherited = values
        .get(parent)
        .and_then(|p| plan.inheritance(p))
        .ok_or_else(|| {
            conflict("The parent's identity or inherited values could not be verified.".into())
        })?;
    Ok(Work::Create { plan, preset })
}

/// The review names the version, so that a later preset cannot be mistaken for this one.
pub(super) fn effect(plan: &Create, preset: Preset) -> Vec<String> {
    let mut lines = vec![format!("Preset: {} v1", preset.label)];
    if let Some(v) = plan.volume {
        lines.push(format!(
            "volsize={} ({} bytes), volblocksize={} ({})",
            format::size(v.size),
            v.size,
            format::size(v.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE)),
            if v.block_size.is_some() {
                "explicit"
            } else {
                "native default"
            }
        ));
    }
    if plan.encrypted {
        lines.push(
            "New encryption root: encryption=on, keyformat=passphrase, keylocation=prompt".into(),
        );
    }
    if let Some(path) = &plan.mountpoint {
        lines.push(format!("mountpoint={path} (Local)"));
    }
    for (setting, value) in &plan.properties {
        let value = match setting {
            Setting::Recordsize => &format!("{} ({value} bytes)", shown(value)),
            _ => value,
        };
        lines.push(format!("{}={value} (Local)", setting.name()));
    }
    for (setting, value, origin) in &plan.inherited {
        lines.push(format!("{}={value} ({})", setting.name(), source(origin)));
    }
    lines
}
