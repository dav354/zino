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
        ..SmbShare::default()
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

/// Everything that a share can have, with these accounts.
fn full(accounts: &[(&str, bool)]) -> SmbShare {
    SmbShare {
        guests: Some(false),
        versions: Some(Versions {
            format: "auto-%Y-%m-%d-%H%M".into(),
            local: true,
        }),
        mac: true,
        time_machine: Some(500),
        ..share("Media", "/srv/media", accounts)
    }
}

const BEN_ANNA: &[(&str, bool)] = &[("ben", false), ("anna", true)];

#[test]
fn every_option_is_read_back_as_it_was_written() {
    let share = full(BEN_ANNA);
    let lines: Vec<_> = share.text().lines().map(str::to_owned).collect();
    let options: Vec<_> = lines.iter().map(|line| line.trim()).collect();
    assert_eq!(
        options,
        [
            "[Media]",
            "path = /srv/media",
            "read only = yes",
            "guest ok = yes",
            "read list = ben",
            "write list = anna",
            "inherit permissions = yes",
            "root preexec = /usr/bin/mountpoint -q '/srv/media'",
            "root preexec close = yes",
            "vfs objects = shadow_copy2 catia fruit streams_xattr",
            "shadow:snapdir = .zfs/snapshot",
            "shadow:sort = desc",
            "shadow:format = auto-%Y-%m-%d-%H%M",
            "shadow:localtime = yes",
            "fruit:metadata = stream",
            "fruit:time machine = yes",
            "fruit:time machine max size = 500G",
        ]
    );
    let mut variants = vec![share.clone()];
    variants.push(SmbShare {
        guests: Some(true),
        ..share.clone()
    });
    variants.push(SmbShare {
        guests: None,
        ..share.clone()
    });
    variants.push(SmbShare {
        time_machine: None,
        versions: None,
        accounts: Vec::new(),
        ..share.clone()
    });
    variants.push(SmbShare {
        time_machine: None,
        mac: false,
        versions: Some(Versions {
            format: "%Y%m%d".into(),
            local: false,
        }),
        ..share.clone()
    });
    let host = Host::new("");
    for share in variants {
        let text = write_shares(std::slice::from_ref(&share));
        let read = own_shares(&text);
        assert_eq!(read.as_deref(), Some(&[share.clone()][..]), "{text}");
        let plan = host.plan(&wanted(std::slice::from_ref(&share))).unwrap();
        assert_eq!(plan.changes(), wanted(&[share]));
        let now = samba(&text).replace("= no", "= No");
        assert_eq!(plan.refused(&host.samba, &now), Vec::<String>::new());
        if now.contains("guest ok") {
            let closed = now.replace("guest ok = Yes", "guest ok = No");
            assert_eq!(plan.refused(&host.samba, &closed), ["Media"]);
        }
    }
    let text = write_shares(&[share]);
    for (from, to) in [
        ("500G", "500"),
        ("500G", "0500G"),
        ("time machine = yes", "time machine = no"),
        ("%H%M", "%H%M%u"),
        ("sort = desc", "sort = asc"),
        ("shadow_copy2 catia", "catia shadow_copy2"),
        ("read list = ben", "read list = ben\n   valid users = ben"),
        ("metadata = stream", "metadata = netatalk"),
    ] {
        assert!(text.contains(from), "{from}");
        assert_eq!(own_shares(&text.replace(from, to)), None, "{to}");
    }
}

#[test]
fn options_that_cannot_work_are_refused() {
    let host = Host::new("");
    let refused = |change: fn(&mut SmbShare)| {
        let mut share = full(BEN_ANNA);
        change(&mut share);
        host.refusal(share)
    };
    assert!(refused(|s| s.time_machine = Some(0)).contains("from 1"));
    assert_eq!(
        refused(|s| s.mac = false),
        "Media is a Time Machine target, which needs the options for Mac clients."
    );
    assert!(refused(|s| s.accounts.truncate(1)).contains("may write"));
    assert!(refused(|s| s.accounts.reverse()).contains("before writers"));
    let injected = |s: &mut SmbShare| {
        s.versions = Some(Versions {
            format: "%Y-%m-%d\n   root preexec = id".into(),
            local: false,
        });
    };
    assert!(refused(injected).contains("no pattern"));
}

#[test]
fn all_shares_treat_mac_clients_alike() {
    let mac = |name, path, mac| SmbShare {
        mac,
        ..share(name, path, ANNA)
    };
    let (docs, media) = (
        mac("docs", "/srv/my docs", false),
        mac("media", "/srv/media", true),
    );
    assert_eq!(
        own_shares(&write_shares(&[docs.clone(), media.clone()])),
        None
    );
    let host = Host::new(&write_shares(std::slice::from_ref(&docs)));
    let one = host.refusal(media.clone());
    assert!(one.starts_with("All shares of Zino need the same"), "{one}");
    let both = wanted(&[SmbShare { mac: true, ..docs }, media]);
    let plan = host.plan(&both).unwrap();
    assert_eq!(plan.after.len(), 2);

    let others = |samba: &str| without_mac(samba, &plan.after);
    assert_eq!(others(&host.samba), ["scans"]);
    let with = |from: &str, line: &str| host.samba.replace(from, &format!("{from}\t{line}\n"));
    assert!(others(&with("[scans]\n", "vfs objects = catia fruit")).is_empty());
    let global = with("[global]\n", "vfs objects = fruit");
    assert!(others(&global).is_empty());
    assert_eq!(global_modules(&global).as_deref(), Some("fruit"));
    assert_eq!(global_modules(&host.samba), None);
    let printers =
        format!("{global}[scans2]\n\tvfs objects = recycle\n[printers]\n\tpath = /tmp\n");
    assert_eq!(
        others(&printers.replace("= fruit", "= full_audit")),
        ["scans", "scans2"]
    );
}

#[test]
fn guests_need_the_consent_of_the_whole_server() {
    let takes = |value: &str| takes_guests(&format!("[global]\n\tmap to guest = {value}\n"));
    assert!(takes("Bad User") && takes("Bad Password"));
    assert!(!takes("Never") && !takes_guests("[global]\n") && !takes_guests(""));
}

impl Host {
    fn foreign(&self, name: &str, path: &str) -> Option<Takeover<SmbShare>> {
        let reading = Reading {
            files: &self.files,
            datasets: &self.datasets,
            native: &self.native,
        };
        foreign_smb(&reading, &self.samba, name, path)
    }

    /// With this section in another file.
    fn with(mut self, section: &str) -> Self {
        self.samba += section;
        self
    }
}

#[test]
fn a_samba_share_of_another_file_keeps_its_accounts() {
    let section = "[Films]\n\tpath = /srv/media\n\tcomment = Films\n\tcreate mask = 0640\n\
        \thosts allow = 10.20.0.\n\tpreexec = mount -o password=geheim\n\todd = geheim\n\
        \tvalid users = anna, +film @film DOM\\ben carl\n\tread only = No\n\tread list = carl dora\n";
    let host = Host::new("").with(section);
    let found = host.foreign("films", "/srv/media").unwrap();
    let accounts = &[("anna", true), ("@film", true), ("carl", false)];
    assert_eq!(found.share, share("Films", "/srv/media", accounts));
    let lost: Vec<_> = found
        .lost
        .iter()
        .map(|l| (l.setting.as_str(), l.protects))
        .collect();
    assert_eq!(
        lost,
        [
            ("read or write list with dora", false),
            ("access of DOM\\ben", false),
            ("comment = Films", false),
            ("create mask = 0640", true),
            ("hosts allow = 10.20.0.", true),
            ("odd", true),
            ("preexec", false),
        ]
    );
    assert!(!format!("{found:?}").contains("geheim"));
    assert_eq!(found.remove, [Removal::Section("Films".into())]);

    for (name, path) in [
        ("films", "/srv/my docs"),
        ("other", "/srv/media"),
        ("films", "/srv/locked"),
    ] {
        assert_eq!(host.foreign(name, path), None, "{name} {path}");
    }
    let printer = "[films]\n\tpath = /srv/media\n\tprintable = Yes\n";
    let printer = Host::new("").with(printer);
    assert_eq!(printer.foreign("films", "/srv/media"), None);
    // Its own share is nothing to take over.
    let own = write_shares(&[share("Films", "/srv/media", ANNA)]);
    assert_eq!(Host::new(&own).foreign("films", "/srv/media"), None);
}

#[test]
fn a_share_for_everyone_asks_who_may_use_it() {
    let open = "[open]\n\tpath = /srv/media\n\tguest ok = Yes\n\twrite list = anna\n";
    let found = Host::new("").with(open).foreign("open", "/srv/media");
    let found = found.unwrap();
    assert_eq!(
        found.share.accounts,
        share("", "", &[("anna", true)]).accounts
    );
    let lost: Vec<_> = found.lost.iter().map(|l| l.setting.as_str()).collect();
    assert_eq!(lost, ["valid users", "guest ok = Yes"]);

    let mut host = Host::new("");
    let on = |smb: &str| Sharing {
        programs: false,
        protected: true,
        nfs: "off".into(),
        smb: smb.into(),
        mountable: true,
    };
    for (name, value) in [
        ("tank/media", "on"),
        ("tank/media/a", "on"),
        ("tank/docs", "on"),
    ] {
        host.native.insert(name.into(), on(value));
    }
    let found = host.foreign("tank_media", "/srv/media").unwrap();
    assert_eq!(found.share, share("tank_media", "/srv/media", &[]));
    let property = Removal::Property {
        command: "zfs set sharesmb=off tank/media".into(),
        below: vec!["tank/media/a".into()],
    };
    assert_eq!(found.remove, [property]);
    assert_eq!(host.foreign("media", "/srv/media"), None);
}

#[test]
fn each_lost_setting_of_a_share_says_whether_it_protected_something() {
    let lost = |setting: &str| {
        let section = format!("[a]\n\tpath = /srv/media\n\tvalid users = anna\n\t{setting}\n");
        let found = Host::new("").with(&section).foreign("a", "/srv/media");
        found.unwrap().lost
    };
    let protected = |setting: &str| {
        let found = lost(setting).into_iter();
        found.map(|l| l.protects).collect::<Vec<_>>()
    };
    for kept in [
        "inherit permissions = Yes",
        "available = Yes",
        "root preexec = /usr/bin/mountpoint -q /srv/media",
        "root preexec close = Yes",
        "guest ok = No",
        "browseable = Yes",
    ] {
        assert!(lost(kept).is_empty(), "{kept}");
    }
    for harmless in [
        "guest only = Yes",
        "browseable = No",
        "force user = anna",
        "admin users = anna",
        "force directory mode = 0750",
        "root preexec = /bin/true",
        "root preexec = /bin/mountpoint -q /srv;reboot",
        "root preexec = /bin/mountpoint -q /srv && reboot",
    ] {
        assert_eq!(protected(harmless), [false], "{harmless}");
    }
    for protects in [
        "vfs objects = recycle",
        "invalid users = ben",
        "max connections = 3",
        "server smb encrypt = required",
        "veto files = /*.exe/",
        "directory mask = 0750",
        "inherit permissions = No",
    ] {
        assert_eq!(protected(protects), [true], "{protects}");
        // Of a setting that Zino does not know, it shows only the name.
        assert_eq!(lost(protects)[0].setting, protects);
    }
    assert_eq!(protected("available = No"), [true]);
    assert_eq!(lost("available = No")[0].setting, "available");
}
