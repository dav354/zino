use super::*;
use crate::dataset::Dataset;
use crate::zpool::{Capture, ReadError};

/// A configuration that reads Zino's file, as `testparm -s` prints it, with these shares.
fn samba(own: &str) -> String {
    let own = own.lines().filter(|line| !line.starts_with('#'));
    let own: Vec<_> = own.map(|line| line.replace("= yes", "= Yes")).collect();
    format!(
        "# Global parameters\n[global]\n\tworkgroup = LAB\n\tinclude = {OWN_SHARES}\n\n\n\
         [scans]\n\tpath = /srv/scans\n\n\n{}\n",
        own.join("\n").replace("   read only = Yes\n", "")
    )
}

fn share(name: &str, path: &str, accounts: &[(&str, bool)]) -> SmbShare {
    let access = |(who, write): &(&str, bool)| Access {
        who: (*who).into(),
        write: *write,
    };
    SmbShare {
        name: name.into(),
        path: path.into(),
        accounts: accounts.iter().map(access).collect(),
    }
}

fn wanted(shares: &[SmbShare]) -> SmbChanges {
    let shares = shares.iter().map(|s| (key(&s.name), Some(s.clone())));
    shares.collect()
}

struct Host {
    files: Files,
    samba: String,
    datasets: BTreeMap<String, Dataset>,
    native: BTreeMap<String, Sharing>,
}

impl Host {
    fn new(own: &str) -> Self {
        let datasets = [
            ("tank/media", "/srv/media", true),
            ("tank/docs", "/srv/my docs", true),
            ("tank/locked", "/srv/locked", false),
            ("tank/odd", "/srv/it's", true),
        ];
        let datasets = datasets
            .map(|(name, at, mounted)| (name.into(), super::tests::filesystem(at, mounted)));
        Self {
            files: Files {
                own_shares: Ok(own.into()),
                ..Files::default()
            },
            samba: samba(own),
            datasets: datasets.into(),
            native: BTreeMap::new(),
        }
    }

    fn plan(&self, changes: &SmbChanges) -> Result<SmbPlan, Refused> {
        let reading = Reading {
            files: &self.files,
            datasets: &self.datasets,
            native: &self.native,
        };
        SmbPlan::inspect(&reading, Ok(&self.samba), changes)
    }

    fn refusal(&self, share: SmbShare) -> String {
        match self.plan(&wanted(&[share])) {
            Err(Refused::Wanted(why)) => why,
            other => panic!("{other:?}"),
        }
    }
}

const ANNA: &[(&str, bool)] = &[("anna", true), ("@film", false)];

#[test]
fn the_own_samba_file_is_read_back_only_as_it_was_written() {
    let shares = [
        share("Media", "/srv/media", ANNA),
        share("my docs", "/srv/my docs", &[("ben", false)]),
    ];
    let text = write_shares(&shares);
    assert!(text.contains(
        "[Media]\n   path = /srv/media\n   read only = yes\n   valid users = anna @film\n   \
         write list = anna\n   inherit permissions = yes\n   root preexec = /usr/bin/mountpoint -q '/srv/media'\n   \
         root preexec close = yes\n[my docs]\n"
    ));
    assert_eq!(text.matches("write list").count(), 1);
    assert_eq!(own_shares(&text).as_deref(), Some(&shares[..]));
    assert_eq!(own_shares(""), Some(vec![]));
    assert_eq!(own_shares(&write_shares(&[])), Some(vec![]));
    for foreign in [
        format!("{text}   guest ok = yes\n"),
        format!("{text}# mine\n"),
        text.replace("   root preexec close = yes\n", ""),
        text.replace("   inherit permissions = yes\n", ""),
        text.replace("read only = yes", "read only = no"),
        text.replace("valid users = ben", "valid users = "),
        write_shares(&[shares[1].clone(), shares[0].clone()]),
        write_shares(&[shares[0].clone(), share("MEDIA", "/srv/media", ANNA)]),
    ] {
        assert_eq!(own_shares(&foreign), None, "{foreign}");
    }
}

#[test]
fn a_samba_plan_holds_the_whole_difference() {
    let old = share("Media", "/srv/media", &[("anna", false)]);
    let gone = share("old", "/srv/gone", &[("anna", false)]);
    let host = Host::new(&write_shares(&[old.clone(), gone.clone()]));
    let new = share("Media", "/srv/media", ANNA);
    let docs = share("docs", "/srv/my docs", ANNA);
    let mut changes = wanted(&[new.clone(), docs.clone()]);
    changes.insert("old".into(), None);
    let plan = host.plan(&changes).unwrap();
    assert_eq!(plan.before, [old, gone]);
    assert_eq!(plan.after, [docs, new]);
    assert_eq!(plan.changes(), changes);
    // Nobody uses a share that Samba does not know yet.
    assert_eq!(plan.closing(), ["Media", "old"]);
    let datasets: Vec<_> = plan.datasets.values().map(|t| t.name.as_str()).collect();
    assert_eq!(datasets, ["tank/media", "tank/docs"]);
    let difference = plan.difference();
    assert!(difference.contains(&"+ [docs]".into()) && difference.contains(&"- [old]".into()));
    let media = difference.iter().position(|l| l == "  [Media]").unwrap();
    assert_eq!(
        difference[media + 1..media + 4],
        [
            "-    valid users = anna",
            "+    valid users = anna @film",
            "+    write list = anna"
        ]
    );
    // A share that moves needs both filesystems.
    let moved = share("Media", "/srv/my docs", ANNA);
    let plan = host.plan(&wanted(&[moved])).unwrap();
    assert_eq!(plan.datasets.len(), 2);
}

#[test]
fn only_a_mounted_filesystem_under_a_free_name_can_be_shared() {
    const LONG: &str = match std::str::from_utf8(&[b'a'; 81]) {
        Ok(name) => name,
        Err(_) => panic!(),
    };
    let mut host = Host::new("");
    let media = |name| share(name, "/srv/media", ANNA);
    let longest = "m".repeat(80);
    for name in ["Media", &longest] {
        assert!(host.plan(&wanted(&[media(name)])).is_ok(), "{name}");
    }
    for path in ["/srv/locked", "/srv/media/films"] {
        let why = host.refusal(share("a", path, ANNA));
        assert!(why.starts_with("No filesystem is mounted at"), "{why}");
    }
    assert!(
        host.refusal(share("a", "/srv/it's", ANNA))
            .contains("cannot hold")
    );
    assert_eq!(
        host.refusal(media("Scans")),
        "Another Samba file already defines the share Scans."
    );
    for name in [
        "Homes", "global", "IPC$", "", " a", "a\nb", "a]", "a%u", "#a", "-a", LONG,
    ] {
        host.refusal(media(name));
    }
    for who in [
        "root",
        "",
        "@",
        "-a",
        "anna ben",
        "a,b",
        "+a",
        "@a b",
        "DOM\\anna",
        "%u",
    ] {
        host.refusal(share("a", "/srv/media", &[(who, true)]));
    }
    host.refusal(share("a", "/srv/media", &[]));
    host.refusal(share("a", "/srv/media", &[("anna", true), ("anna", false)]));
    let other = SmbChanges::from([("b".into(), Some(media("a")))]);
    assert_eq!(
        host.plan(&other),
        Err(Refused::Wanted("The share has another name.".into()))
    );
    let on = Sharing {
        nfs: "off".into(),
        smb: "on".into(),
        mountable: true,
        programs: false,
        protected: true,
    };
    host.native.insert("tank/media".into(), on);
    assert!(
        host.refusal(media("a"))
            .contains("zfs set sharesmb=off tank/media")
    );
}

#[test]
fn a_share_that_another_file_adds_to_can_only_be_removed() {
    let own = write_shares(&[share("Media", "/srv/media", ANNA)]);
    let mut host = Host::new(&own);
    host.samba = host
        .samba
        .replace("[Media]\n", "[Media]\n\tguest ok = Yes\n");
    let changed = share("Media", "/srv/media", &[("ben", true)]);
    assert!(host.refusal(changed).starts_with("Another Samba file"));
    assert!(
        host.plan(&SmbChanges::from([("media".into(), None)]))
            .is_ok()
    );
}

#[test]
fn without_a_sound_file_that_samba_reads_there_is_no_plan() {
    let changes = wanted(&[share("a", "/srv/media", ANNA)]);
    let mut host = Host::new("[a]\n   path = /srv/media\n");
    assert_eq!(host.plan(&changes), Err(Refused::Foreign));
    host = Host::new("");
    assert_eq!(host.plan(&SmbChanges::new()), Err(Refused::Unchanged));
    let commented = format!("#\tinclude = {OWN_SHARES}");
    host.samba = host
        .samba
        .replace(&format!("\tinclude = {OWN_SHARES}"), &commented);
    assert_eq!(host.plan(&changes), Err(Refused::NotIncluded));
    host.files.own_shares = Err(ReadError::Denied);
    assert_eq!(host.plan(&changes), Err(Refused::Read(ReadError::Denied)));
}

#[test]
fn samba_has_to_take_exactly_the_plan_and_change_nothing_else() {
    let old = share("old", "/srv/my docs", &[("anna", false)]);
    let host = Host::new(&write_shares(std::slice::from_ref(&old)));
    let mut changes = wanted(&[share("Media", "/srv/media", ANNA)]);
    changes.insert("old".into(), None);
    let plan = host.plan(&changes).unwrap();
    let former = host.samba.as_str();
    let now = samba(&write_shares(&plan.after));
    assert_eq!(plan.refused(former, &now), Vec::<String>::new());
    assert_eq!(plan.refused(former, former), ["Media", "old"]);
    for (from, to, wrong) in [
        ("valid users = anna @film", "valid users = anna", "Media"),
        ("[Media]\n", "[Media]\n\tguest ok = Yes\n", "Media"),
        ("root preexec close = Yes", "", "Media"),
        // A line after the `include` is lost for the rest of its section.
        (
            "\tworkgroup = LAB\n",
            "",
            "[global], whose lines have to come before `include = /etc/samba/zino.conf`",
        ),
        (
            "[scans]\n\tpath = /srv/scans\n",
            "",
            "[scans] of another file",
        ),
        ("[scans]\n", "[new]\n[scans]\n", "[new] of another file"),
    ] {
        assert!(now.contains(from), "{from}");
        assert_eq!(
            plan.refused(former, &now.replace(from, to)),
            [wrong],
            "{to}"
        );
    }
}

#[test]
fn a_filesystem_in_the_own_samba_file_counts_as_shared() {
    let host = Host::new(&write_shares(&[share("a", "/srv/media", ANNA)]));
    let shared = |files: &Files, name| exported(files, &host.datasets, name);
    let mut files = host.files.clone();
    files.exports = Ok(Vec::new());
    assert!(shared(&files, "tank/media") && !shared(&files, "tank/docs"));
    files.own_shares = Err(ReadError::Denied);
    assert!(shared(&files, "tank/docs"));
}

#[test]
fn only_a_direct_include_is_replaced_for_the_trial() {
    let main =
        "[global]\n   Include\t= /etc/samba/zino.conf \n# include = /etc/samba/zino.conf\n[old]\n";
    assert_eq!(
        with_own(main, "/run/x").as_deref(),
        Some("[global]\ninclude = /run/x\n# include = /etc/samba/zino.conf\n[old]\n")
    );
    assert_eq!(with_own("[global]\n", "/run/x"), None);
    assert_eq!(with_own(&main.repeat(2), "/run/x"), None);
}

#[test]
fn a_client_is_listed_once_for_each_share_it_uses() {
    let read = |text: &str| {
        connections(Capture::Success {
            stdout: text.as_bytes(),
            stderr: b"",
        })
    };
    // As Samba 4.22 prints it, without fields that Zino does not read.
    let text = r#"{"version": "4.22.11", "tcons": {
        "1": {"service": "media", "machine": "10.20.0.15", "encryption": {"cipher": ""}},
        "2": {"service": "media", "machine": "10.20.0.15"},
        "3": {"service": "IPC$", "machine": "10.20.0.16"}}}"#;
    let found = read(text).unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|c| (c.share.as_str(), c.machine.as_str()))
        .collect();
    assert_eq!(found, [("IPC$", "10.20.0.16"), ("media", "10.20.0.15")]);
    assert!(read(r#"{"tcons": {}}"#).unwrap().is_empty());
    assert_eq!(read("{}"), Err(ReadError::InvalidOutput));
}
