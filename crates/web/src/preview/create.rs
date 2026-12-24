//! Creation presets propose form values; only the operator's final choices reach the helper.

use super::files::shown;
use super::{
    Refusal, Refused, Work, missing, mountpoint, read_failed, refuse, source, unsupported,
};
use zino_core::change::{Create, DEFAULT_VOLBLOCKSIZE, Setting, Target, check_free, check_path};
use zino_core::dataset::{self, DatasetKind};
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
    if preset.block_size.is_some() != volume.is_some() || !plan.well_formed() {
        return Err(refuse(Refused::Invalid, "Use one valid child name and supported property values. Volume size must be a positive multiple of the block size (a power of two from 512 to 128K).".into()));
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
            "volsize={} bytes, volblocksize={} bytes ({})",
            v.size,
            v.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE),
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
