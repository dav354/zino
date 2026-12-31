//! What a configuration of sanoid does, resolved in the order of its function `init`.
//!
//! Whatever is not plain stays unresolved: sanoid stops at a setting that it does not know, and
//! takes a comment after a value as part of it.

use std::collections::{BTreeMap, BTreeSet};

use crate::change::in_subtree;

const KINDS: [(&str, &str); 6] = [
    ("frequently", "frequent"),
    ("hourly", "hourly"),
    ("daily", "daily"),
    ("weekly", "weekly"),
    ("monthly", "monthly"),
    ("yearly", "yearly"),
];
const TRUE: [&str; 10] = [
    "1", "true", "True", "TRUE", "yes", "Yes", "YES", "on", "On", "ON",
];
const FALSE: [&str; 10] = [
    "0", "false", "False", "FALSE", "no", "No", "NO", "off", "Off", "OFF",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub dataset: String,
    /// With everything below it; `None` if that is not certain.
    pub recursive: Option<bool>,
    /// `None` if only sanoid itself can tell.
    pub rule: Option<Rule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub takes: bool,
    pub prunes: bool,
    /// The number of each kind, in the order of [`KINDS`].
    pub counts: [u32; 6],
}

impl Rule {
    /// `keeps 24 hourly, 30 daily, 3 monthly`
    pub fn describe(&self) -> String {
        let kinds = self
            .counts
            .iter()
            .zip(KINDS)
            .filter(|(count, _)| **count > 0);
        let kinds: Vec<_> = match self.prunes {
            true => kinds
                .map(|(count, (_, name))| format!("{count} {name}"))
                .collect(),
            false => kinds.map(|(_, (_, name))| name.to_owned()).collect(),
        };
        match (kinds.is_empty(), self.prunes) {
            (true, true) => "keeps none".into(),
            (true, false) => "takes none".into(),
            (false, true) => format!("keeps {}", kinds.join(", ")),
            (false, false) => format!("{}, deletes none", kinds.join(", ")),
        }
    }
}

type Values<'a> = BTreeMap<&'a str, &'a str>;

/// The sections in the order of the file, or `None` if anything in it is unusual.
fn sections(text: &str) -> Option<Vec<(&str, Values<'_>)>> {
    let mut sections: Vec<(&str, Values<'_>)> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            let name = name.strip_suffix(']')?.trim();
            if name.is_empty() || sections.iter().any(|(other, _)| *other == name) {
                return None;
            }
            sections.push((name, Values::new()));
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let (key, value) = (key.trim(), value.trim());
        let odd = value.contains([';', '#']) || value.starts_with("<<") || key.is_empty();
        if odd || sections.last_mut()?.1.insert(key, value).is_some() {
            return None;
        }
    }
    Some(sections)
}

fn toggle(value: Option<&str>) -> Option<bool> {
    let value = value?;
    let known = |list: &[&str]| list.contains(&value);
    match (known(&TRUE), known(&FALSE)) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

/// `defaults` is the file of the package, or `None` if it cannot be read.
pub fn policies(text: &str, defaults: Option<&str>) -> Vec<Policy> {
    let defaults = defaults.and_then(sections);
    resolve(text, defaults.as_deref()).unwrap_or_else(|| {
        let names = text.lines().filter_map(|line| {
            let name = line.trim().strip_prefix('[')?.split(']').next()?.trim();
            (!name.starts_with("template_")).then_some(name)
        });
        // One name can have two sections.
        let names: BTreeSet<_> = names.collect();
        let unknown = names.into_iter().map(|name| Policy {
            dataset: name.into(),
            recursive: None,
            rule: None,
        });
        unknown.collect()
    })
}

fn resolve(text: &str, defaults: Option<&[(&str, Values<'_>)]>) -> Option<Vec<Policy>> {
    let of = |all: &[(&str, Values<'_>)], name: &str| {
        all.iter().position(|(section, _)| *section == name)
    };
    let defaults = defaults?;
    let defaults = &defaults[of(defaults, "template_default")?].1;
    let all = sections(text)?;
    let known = |values: &Values<'_>| values.keys().all(|key| defaults.contains_key(key));
    if !all.iter().all(|(_, values)| known(values)) {
        return None;
    }
    let datasets = all
        .iter()
        .filter(|(name, _)| !name.starts_with("template_"));
    let mut policies: Vec<_> = datasets
        .map(|(name, own)| {
            // These two count only in the section itself, never from a template.
            let recursive = match own.get("recursive").copied() {
                None => Some(false),
                Some("zfs") => Some(true),
                Some(value) => toggle(Some(value)),
            };
            let dataset = own.get("path").copied().unwrap_or(name);
            let template = |name: &str| {
                let found = of(&all, &format!("template_{}", name.trim()));
                found.map(|index| &all[index].1)
            };
            let used = own.get("use_template").copied();
            let used = used.map(|names| names.split(',').map(template).collect::<Option<Vec<_>>>());
            let rule = used.unwrap_or(Some(Vec::new())).and_then(|used| {
                // The last one that has a value counts.
                let layers = [Some(defaults), template("default")].into_iter().flatten();
                let layers: Vec<_> = layers.chain(used).chain([own]).collect();
                let value = |key: &str| layers.iter().rev().find_map(|layer| layer.get(key));
                let toggle = |key: &str| toggle(value(key).copied());
                let mut counts = [0; 6];
                for (count, (key, _)) in counts.iter_mut().zip(KINDS) {
                    *count = value(key)?.parse().ok()?;
                }
                let odd = ["skip_children", "process_children_only"];
                (!odd.iter().any(|key| own.contains_key(key))).then_some(())?;
                Some(Rule {
                    takes: toggle("autosnap")?,
                    prunes: toggle("autoprune")?,
                    counts,
                })
            });
            Policy {
                dataset: dataset.into(),
                recursive,
                rule,
            }
        })
        .collect();
    // Below a recursive section the order of the file decides which values count.
    let above: Vec<_> = policies
        .iter()
        .filter(|policy| policy.recursive != Some(false))
        .map(|policy| policy.dataset.clone())
        .collect();
    for policy in &mut policies {
        let overlaps = |above: &&String| in_subtree(&policy.dataset, above);
        let own = usize::from(policy.recursive != Some(false));
        if above.iter().filter(overlaps).count() > own {
            policy.rule = None;
        }
    }
    Some(policies)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULTS: &str = "[version]\nversion = 2\n[template_default]\npath =\nrecursive =\n\
        use_template =\nskip_children =\nprocess_children_only =\nautoprune = yes\nfrequently = 0\n\
        hourly = 48\ndaily = 90\nweekly = 0\nmonthly = 6\nyearly = 0\nautosnap = 1\n";

    fn brief(text: &str) -> Vec<(String, Option<bool>, String)> {
        let policies = policies(text, Some(DEFAULTS)).into_iter();
        let brief = policies.map(|p| {
            let rule = p.rule.map(|rule| (rule.takes, rule.describe()));
            let rule = match rule {
                None => "?".into(),
                Some((true, text)) => text,
                Some((false, text)) => format!("off, {text}"),
            };
            (p.dataset, p.recursive, rule)
        });
        brief.collect()
    }

    /// The expected values are those of sanoid 2.2.0 and 2.3.0, taken from their function `init`.
    #[test]
    fn plain_files_resolve_like_sanoid_does() {
        let text = "# [tank/commented]\n[tank/media]\n\tuse_template = production, short\n\
            \trecursive = yes\n\n[tank/with space]\nhourly=1\n; [tank/also]\n[tank/data]\n\
            use_template=nested\n[tank/moved]\npath = tank/elsewhere\nrecursive = zfs\n\
            autosnap = Off\n[tank/none]\nautosnap=no\nautoprune=no\n[tank/zero]\nhourly=0\ndaily=0\n\
            monthly=0\nfrequently=0\n[template_production]\nhourly = 36\ndaily = 30\nrecursive = yes\n\
            [template_short]\ndaily = 7\nyearly = 2\n[template_nested]\nuse_template = production\n\
            weekly = 4\n[template_default]\nfrequently = 2\nrecursive = yes\n";
        let expected = [
            (
                "tank/media",
                true,
                "keeps 2 frequent, 36 hourly, 7 daily, 6 monthly, 2 yearly",
            ),
            (
                "tank/with space",
                false,
                "keeps 2 frequent, 1 hourly, 90 daily, 6 monthly",
            ),
            (
                "tank/data",
                false,
                "keeps 2 frequent, 48 hourly, 90 daily, 4 weekly, 6 monthly",
            ),
            (
                "tank/elsewhere",
                true,
                "off, keeps 2 frequent, 48 hourly, 90 daily, 6 monthly",
            ),
            (
                "tank/none",
                false,
                "off, frequent, hourly, daily, monthly, deletes none",
            ),
            ("tank/zero", false, "keeps none"),
        ];
        let expected =
            expected.map(|(name, recursive, text)| (name.into(), Some(recursive), text.into()));
        assert_eq!(brief(text), expected);
    }

    #[test]
    fn anything_unusual_is_left_to_the_file() {
        for text in [
            // sanoid takes the comment as part of the value.
            "[a]\nrecursive = yes ; all",
            "[a]\ndaily = 5 # few",
            // It does not start with these.
            "[a]\ndayly = 5",
            "[a]\nDaily = 5",
            "[a]\ndaily",
            "[a]\ndaily = 5\ndaily = 6",
            "[a]\ndaily = 5\n[a]\nhourly = 6",
            "[a]\ndaily = <<E\n5\nE",
            "[a]\n= 5",
        ] {
            assert_eq!(brief(text), [("a".into(), None, "?".into())], "{text}")
        }
        for text in [
            "[a]\nhourly =",
            "[a]\nautosnap = maybe",
            "[a]\nuse_template = missing",
            "[a]\nprocess_children_only = yes",
        ] {
            assert_eq!(
                brief(text),
                [("a".into(), Some(false), "?".into())],
                "{text}"
            );
        }
        assert_eq!(policies("[a]", None)[0].rule, None);
    }

    #[test]
    fn a_section_below_a_recursive_one_depends_on_the_order() {
        let text = "[a]\nrecursive = yes\n[a/b]\nhourly = 1\n[ab]\nhourly = 1";
        let rules: Vec<_> = brief(text).into_iter().map(|(.., rule)| rule).collect();
        assert_eq!(
            rules,
            [
                "keeps 48 hourly, 90 daily, 6 monthly",
                "?",
                "keeps 1 hourly, 90 daily, 6 monthly"
            ]
        );
    }
}
