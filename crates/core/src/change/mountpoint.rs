//! Where a filesystem is mounted. OpenZFS itself accepts almost any path.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Target, in_subtree};
use crate::dataset::{Dataset, DatasetKind, Source, valid_name};
use crate::share::shareable;

/// Far below the limits of the kernel and of OpenZFS, also for the children.
const MAX_PATH: usize = 1024;

/// Directories of the system. Nothing is mounted on them or below them.
const SYSTEM: [&str; 16] = [
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/libx32", "/proc", "/root",
    "/run", "/sbin", "/sys", "/tmp", "/usr", "/var",
];

/// One filesystem that ends up elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub dataset: Target,
    pub mounted: bool,
    pub from: String,
    pub to: String,
}

/// Set or inherit `mountpoint` of one mounted filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountpointChange {
    /// `None` inherits it.
    pub path: Option<String>,
    /// The filesystem, then those below that inherit from it, by name.
    pub moves: Vec<Move>,
}

/// Why there is no plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MountBlocked {
    /// The path itself is not acceptable, and why.
    Path(&'static str),
    Missing,
    /// A volume, or a filesystem that OpenZFS does not mount or mounts elsewhere for now.
    NotMounted,
    /// The host needs it where it is.
    System,
    /// The parent has no path to inherit.
    NoParent,
    Unchanged,
    /// Another filesystem has this path.
    Taken {
        path: String,
        dataset: String,
    },
}

pub(super) fn of_system(path: &str) -> bool {
    matches!(path, "/" | "/home") || SYSTEM.iter().any(|dir| in_subtree(path, dir))
}

/// Whether Zino mounts something at `path`, as far as the path alone tells.
pub fn check_path(path: &str) -> Result<(), MountBlocked> {
    let refuse = |why| Err(MountBlocked::Path(why));
    let Some(relative) = path.strip_prefix('/') else {
        return refuse("The path must start with /.");
    };
    if relative
        .split('/')
        .any(|part| matches!(part, "" | "." | ".."))
    {
        return refuse("Write the path without a / at its end, empty parts, . and ..");
    }
    if path.len() >= MAX_PATH || !shareable(path) {
        return refuse(
            "The path is too long or contains a quote, backslash, %, # or control character.",
        );
    }
    if of_system(path) {
        return refuse("This directory belongs to the system.");
    }
    Ok(())
}

/// Whether no filesystem but those in `moving` has `path`, mounted or not.
pub fn check_free(
    listed: &BTreeMap<String, Dataset>,
    path: &str,
    moving: &[Move],
) -> Result<(), MountBlocked> {
    let holder = listed.iter().find(|(name, dataset)| {
        matches!(&dataset.kind, DatasetKind::Filesystem { mountpoint, .. } if mountpoint.value == path)
            && !moving.iter().any(|m| m.dataset.name == **name)
    });
    match holder {
        None => Ok(()),
        Some((dataset, _)) => Err(MountBlocked::Taken {
            path: path.into(),
            dataset: dataset.clone(),
        }),
    }
}

/// The path that `dataset` has without one of its own.
pub fn inherited_path(listed: &BTreeMap<String, Dataset>, dataset: &str) -> Option<String> {
    let Some((parent, name)) = dataset.rsplit_once('/') else {
        return Some(format!("/{dataset}"));
    };
    match &listed.get(parent)?.kind {
        DatasetKind::Filesystem { mountpoint, .. } if mountpoint.value.starts_with('/') => {
            Some(format!("{}/{name}", mountpoint.value.trim_end_matches('/')))
        }
        _ => None,
    }
}

impl MountpointChange {
    pub fn inspect(
        listed: &BTreeMap<String, Dataset>,
        dataset: &str,
        path: Option<&str>,
    ) -> Result<Self, MountBlocked> {
        let found = listed.get(dataset).ok_or(MountBlocked::Missing)?;
        let DatasetKind::Filesystem { mountpoint, .. } = &found.kind else {
            return Err(MountBlocked::NotMounted);
        };
        let from = found.mounted_at().ok_or(MountBlocked::NotMounted)?;
        if mountpoint.source == Source::Temporary {
            return Err(MountBlocked::NotMounted);
        }
        if of_system(from) {
            return Err(MountBlocked::System);
        }
        let to = match path {
            Some(path) => path.to_owned(),
            None => inherited_path(listed, dataset).ok_or(MountBlocked::NoParent)?,
        };
        check_path(&to)?;
        if to == from {
            return Err(MountBlocked::Unchanged);
        }
        let moves: Vec<_> = listed
            .iter()
            .filter(|(name, _)| in_subtree(name, dataset))
            .filter_map(|(name, found)| {
                let DatasetKind::Filesystem {
                    mounted,
                    mountpoint,
                } = &found.kind
                else {
                    return None;
                };
                let follows = match &mountpoint.source {
                    _ if name == dataset => true,
                    Source::Default => true,
                    // From the filesystem or from above it, not from one in between.
                    Source::Inherited(source) => in_subtree(dataset, source),
                    _ => false,
                };
                follows.then(|| Move {
                    dataset: Target {
                        name: name.clone(),
                        guid: found.guid.to_string(),
                    },
                    mounted: *mounted,
                    from: mountpoint.value.clone(),
                    to: format!("{to}{}", &name[dataset.len()..]),
                })
            })
            .collect();
        if moves.iter().any(|m| in_subtree(&to, &m.from)) {
            return Err(MountBlocked::Path(
                "The path lies inside the filesystem that would move.",
            ));
        }
        for m in &moves {
            check_free(listed, &m.to, &moves)?;
        }
        Ok(Self {
            path: path.map(str::to_owned),
            moves,
        })
    }

    /// The filesystem that gets or loses its own path.
    pub fn dataset(&self) -> &str {
        self.moves.first().map_or("", |m| &m.dataset.name)
    }

    /// Where it will be mounted.
    pub fn target(&self) -> &str {
        self.moves.first().map_or("", |m| &m.to)
    }

    pub fn well_formed(&self) -> bool {
        !self.moves.is_empty()
            && self
                .moves
                .iter()
                .all(|m| valid_name(&m.dataset.name) && in_subtree(&m.dataset.name, self.dataset()))
            && self
                .path
                .as_deref()
                .is_none_or(|path| path == self.target())
            && check_path(self.target()).is_ok()
    }

    pub fn args(&self) -> Vec<String> {
        mountpoint_args(self.dataset(), self.path.as_deref())
    }

    /// Everything has its new path, and what was mounted is mounted again.
    pub fn verified(&self, listed: &BTreeMap<String, Dataset>) -> bool {
        self.moves.iter().enumerate().all(|(i, m)| {
            listed.get(&m.dataset.name).is_some_and(|found| {
                let DatasetKind::Filesystem {
                    mounted,
                    mountpoint,
                } = &found.kind
                else {
                    return false;
                };
                let own = mountpoint.source == Source::Local;
                found.guid.to_string() == m.dataset.guid
                    && mountpoint.value == m.to
                    && (*mounted || !m.mounted)
                    && own == (i == 0 && self.path.is_some())
            })
        })
    }
}

/// The command for `dataset`; `None` inherits the path.
pub fn mountpoint_args(dataset: &str, path: Option<&str>) -> Vec<String> {
    let (command, value) = match path {
        Some(path) => ("set", format!("mountpoint={path}")),
        None => ("inherit", "mountpoint".into()),
    };
    vec![command.into(), "--".into(), value, dataset.into()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::Property;

    fn listing() -> BTreeMap<String, Dataset> {
        let local = Source::Local;
        let from = |name: &str| Source::Inherited(name.into());
        [
            ("tank", true, "/srv/tank", local.clone()),
            ("tank/a", true, "/srv/tank/a", from("tank")),
            ("tank/a/kid", true, "/srv/tank/a/kid", from("tank")),
            ("tank/a/locked", false, "/srv/tank/a/locked", from("tank")),
            ("tank/a/own", true, "/srv/own", local.clone()),
            ("tank/a/own/deep", true, "/srv/own/deep", from("tank/a/own")),
            ("tank/ab", true, "/srv/tank/ab", from("tank")),
            ("tank/none", false, "none", local),
            ("tank/none/x", false, "none", from("tank/none")),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, mounted, at, source))| {
            let mountpoint = Property {
                value: at.into(),
                source,
            };
            let dataset = Dataset {
                guid: i as u64 + 1,
                used_bytes: 0,
                available_bytes: 0,
                referenced_bytes: 0,
                kind: DatasetKind::Filesystem {
                    mounted,
                    mountpoint,
                },
            };
            (name.into(), dataset)
        })
        .collect()
    }

    fn set(listed: &mut BTreeMap<String, Dataset>, name: &str, at: &str, by: Source, on: bool) {
        listed.get_mut(name).unwrap().kind = DatasetKind::Filesystem {
            mounted: on,
            mountpoint: Property {
                value: at.into(),
                source: by,
            },
        };
    }

    #[test]
    fn paths_of_the_system_and_unusual_ones_are_refused() {
        for path in [
            "/tank",
            "/srv",
            "/home/anna",
            "/homes",
            "/usrdata",
            "/mnt/a b/ä..x",
            &format!("/{}", "a".repeat(1022)),
        ] {
            assert_eq!(check_path(path), Ok(()), "{path}");
        }
        for path in [
            "",
            "srv",
            "/",
            "//srv",
            "/srv/",
            "/srv//a",
            "/srv/./a",
            "/srv/../etc",
            "/srv/..",
            "/srv/a\"",
            "/srv/a\n",
            "/srv/%S",
            "/home",
            "/etc",
            "/etc/zz",
            "/usr/local/x",
            "/var/lib/x",
            "/root",
            "/tmp/x",
            &format!("/{}", "a".repeat(1023)),
        ] {
            assert!(
                matches!(check_path(path), Err(MountBlocked::Path(_))),
                "{path}"
            );
        }
    }

    #[test]
    fn those_that_inherit_the_path_move_along() {
        let listed = listing();
        let plan = MountpointChange::inspect(&listed, "tank/a", Some("/data")).unwrap();
        let moves: Vec<_> = plan
            .moves
            .iter()
            .map(|m| (m.dataset.name.as_str(), m.from.as_str(), m.to.as_str()))
            .collect();
        assert_eq!(
            moves,
            [
                ("tank/a", "/srv/tank/a", "/data"),
                ("tank/a/kid", "/srv/tank/a/kid", "/data/kid"),
                ("tank/a/locked", "/srv/tank/a/locked", "/data/locked"),
            ]
        );
        assert!(plan.well_formed());
        assert_eq!(plan.args(), ["set", "--", "mountpoint=/data", "tank/a"]);
        assert!(!plan.verified(&listed));

        let mut after = listed.clone();
        let from = || Source::Inherited("tank/a".into());
        set(&mut after, "tank/a", "/data", Source::Local, true);
        set(&mut after, "tank/a/kid", "/data/kid", from(), true);
        set(&mut after, "tank/a/locked", "/data/locked", from(), false);
        assert!(plan.verified(&after));
        let mut lost = after.clone();
        set(&mut lost, "tank/a/kid", "/data/kid", from(), false);
        assert!(!plan.verified(&lost), "a child is not mounted again");
        let mut replaced = after.clone();
        replaced.get_mut("tank/a").unwrap().guid = 99;
        assert!(!plan.verified(&replaced));
        let mut elsewhere = after.clone();
        set(&mut elsewhere, "tank/a", "/data", from(), true);
        assert!(!plan.verified(&elsewhere), "the path is not its own");

        // Back to the inherited path.
        let back = MountpointChange::inspect(&after, "tank/a", None).unwrap();
        assert_eq!(back.target(), "/srv/tank/a");
        assert_eq!(back.args(), ["inherit", "--", "mountpoint", "tank/a"]);
        assert_eq!(back.moves.len(), 3);
        assert!(back.well_formed() && back.verified(&listed));
        assert!(!back.verified(&after));
    }

    #[test]
    fn a_pool_without_a_path_of_its_own_is_mounted_below_the_root() {
        let listed = listing();
        assert_eq!(inherited_path(&listed, "tank").as_deref(), Some("/tank"));
        assert_eq!(
            inherited_path(&listed, "tank/new").as_deref(),
            Some("/srv/tank/new")
        );
        assert_eq!(inherited_path(&listed, "tank/none/new"), None);
        assert_eq!(inherited_path(&listed, "gone/new"), None);
        let mut root = listed;
        set(&mut root, "tank", "/", Source::Local, true);
        assert_eq!(inherited_path(&root, "tank/new").as_deref(), Some("/new"));
        set(&mut root, "tank", "/tank", Source::Default, true);
        set(&mut root, "tank/ab", "/tank/ab", Source::Default, true);
        let plan = MountpointChange::inspect(&root, "tank", Some("/data")).unwrap();
        assert!(plan.moves.iter().any(|m| m.to == "/data/ab"));
        for at in ["/", "/home", "/var/lib/vz"] {
            set(&mut root, "tank", at, Source::Local, true);
            let plan = MountpointChange::inspect(&root, "tank", Some("/data"));
            assert_eq!(plan, Err(MountBlocked::System), "{at}");
        }
    }

    #[test]
    fn nothing_is_planned_where_data_could_be_hidden() {
        let mut listed = listing();
        let inspect = |listed: &_, name, path| MountpointChange::inspect(listed, name, path);
        let taken = |path: &str, dataset: &str| {
            Err(MountBlocked::Taken {
                path: path.into(),
                dataset: dataset.into(),
            })
        };
        assert_eq!(
            inspect(&listed, "tank/a", Some("/srv/own")),
            taken("/srv/own", "tank/a/own")
        );
        // The new place of a child counts as well, and a filesystem that is not mounted.
        set(&mut listed, "tank/ab", "/data/kid", Source::Local, false);
        assert_eq!(
            inspect(&listed, "tank/a", Some("/data")),
            taken("/data/kid", "tank/ab")
        );
        for (name, path, why) in [
            ("tank/a", Some("/srv/tank/a"), MountBlocked::Unchanged),
            ("tank/a", None, MountBlocked::Unchanged),
            ("gone", Some("/data"), MountBlocked::Missing),
            ("tank/a/locked", Some("/x"), MountBlocked::NotMounted),
            ("tank/none", Some("/x"), MountBlocked::NotMounted),
        ] {
            assert_eq!(inspect(&listed, name, path), Err(why), "{name}");
        }
        for (name, path) in [
            ("tank/a", Some("/srv/tank/a/in")),
            ("tank/a", Some("/srv/tank/a/kid/in")),
            ("tank/a", Some("/etc/a")),
        ] {
            let refused = inspect(&listed, name, path);
            assert!(matches!(refused, Err(MountBlocked::Path(_))), "{path:?}");
        }
        set(
            &mut listed,
            "tank/a",
            "/srv/tank/a",
            Source::Temporary,
            true,
        );
        assert_eq!(
            inspect(&listed, "tank/a", Some("/data")),
            Err(MountBlocked::NotMounted)
        );
        set(&mut listed, "tank/none/x", "/x", Source::Local, true);
        assert_eq!(
            inspect(&listed, "tank/none/x", None),
            Err(MountBlocked::NoParent)
        );
    }

    #[test]
    fn a_plan_that_contradicts_itself_is_malformed() {
        let plan = MountpointChange::inspect(&listing(), "tank/a", Some("/data")).unwrap();
        let change = |edit: fn(&mut MountpointChange)| {
            let mut plan = plan.clone();
            edit(&mut plan);
            plan.well_formed()
        };
        assert!(!change(|p| p.moves.clear()));
        assert!(!change(|p| p.path = Some("/other".into())));
        assert!(!change(|p| p.moves[1].dataset.name = "tank/b".into()));
        assert!(!change(|p| p.moves[1].dataset.name = "tank/a/@".into()));
        assert!(!change(|p| {
            p.path = None;
            p.moves[0].to = "/etc".into();
        }));
    }
}
