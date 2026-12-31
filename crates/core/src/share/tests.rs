use super::*;
use crate::dataset::{Property, Source};

pub(super) fn filesystem(at: &str, mounted: bool) -> Dataset {
    Dataset {
        guid: 1,
        used_bytes: 0,
        available_bytes: 0,
        referenced_bytes: 0,
        kind: DatasetKind::Filesystem {
            mounted,
            mountpoint: Property {
                value: at.into(),
                source: Source::Default,
            },
        },
    }
}

fn saved(files: &[(&str, &str)]) -> Vec<(String, String)> {
    let files = files.iter();
    files.map(|(p, t)| ((*p).into(), (*t).into())).collect()
}

fn access(share: &Share) -> Vec<(&str, bool)> {
    let access = share.access.iter();
    access.map(|a| (a.who.as_str(), a.write)).collect()
}

/// As the Debian guest with nfs-utils 2.8.3 wrote them on 2026-12-24.
const ETAB: &str = "\
/srv/media\t10.20.0.0/24(ro,sync,wdelay,hide,nocrossmnt,secure,root_squash,no_all_squash,no_subtree_check,secure_locks,acl,no_pnfs,mountpoint,anonuid=65534,anongid=65534,sec=sys,ro,secure,root_squash,no_all_squash)
/srv/media\t10.99.0.0/16(rw,sync,wdelay,hide,nocrossmnt,secure,root_squash,no_all_squash,no_subtree_check,secure_locks,acl,no_pnfs,mountpoint,anonuid=65534,anongid=65534,sec=sys,rw,secure,root_squash,no_all_squash)
/srv/with\\040space\t*(ro,sync,wdelay,hide,nocrossmnt,secure,root_squash,no_all_squash,no_subtree_check,secure_locks,acl,no_pnfs,anonuid=65534,anongid=65534,sec=sys,ro,secure,root_squash,no_all_squash)
";
const MEDIA: &str = "\
# Written by Zino. It does not touch this file after a change by hand.
/srv/media 10.20.0.0/24(ro,sync,root_squash,sec=sys,no_subtree_check,mountpoint) 10.99.0.0/16(rw,sync,root_squash,sec=sys,no_subtree_check,mountpoint)
";

#[test]
fn exports_are_compared_with_what_the_server_offers() {
    let files = saved(&[
        (
            EXPORTS,
            "# mine\n\"/srv/with space\" *(ro) # all\n\nsrv/relative *(ro)\n",
        ),
        (OWN_EXPORTS, MEDIA),
    ]);
    let shares = nfs::shares(&files, ETAB);
    let [space, media] = &shares[..] else {
        panic!("{shares:?}")
    };
    assert_eq!(
        (space.origin, space.state),
        (Origin::External, State::Active)
    );
    assert_eq!(
        (space.path.as_str(), space.guarded),
        ("/srv/with space", false)
    );
    assert_eq!(
        (media.origin, media.state),
        (Origin::Managed, State::Active)
    );
    assert!(media.guarded);
    assert_eq!(
        access(media),
        [("10.20.0.0/24", false), ("10.99.0.0/16", true)]
    );
}

#[test]
fn a_hand_edit_of_the_own_file_is_not_called_managed() {
    let edited = MEDIA.replace("(ro,sync", "(ro,insecure,sync");
    let shares = nfs::shares(&saved(&[(OWN_EXPORTS, &edited)]), ETAB);
    assert_eq!(shares[0].origin, Origin::Edited);
}

#[test]
fn one_file_server_is_enough_to_show_shares() {
    let servers = |smb, nfs| Servers { smb, nfs };
    assert!(servers(true, false).any() && servers(false, true).any());
    assert!(!servers(false, false).any());
}

#[test]
fn the_number_of_threads_tells_whether_the_server_runs() {
    assert!(nfsd_runs("rc 0 0 0\nth 16 0 0.000\n"));
    assert!(!nfsd_runs("rc 0 0 0\nth 0 0 0.000\n"));
    assert!(!nfsd_runs(""));
}

#[test]
fn an_export_that_is_only_saved_or_only_in_use_says_so() {
    let changed = MEDIA.replace("(ro", "(rw");
    for text in [
        changed.as_str(),
        "/srv/media 10.20.0.0/24(ro,mp) 10.1.1.1(ro,mp)\n",
    ] {
        let shares = nfs::shares(&saved(&[(EXPORTS, text)]), ETAB);
        assert_eq!(shares[0].state, State::Inactive, "{text}");
    }
    let shares = nfs::shares(&[], ETAB);
    assert_eq!(shares.len(), 3);
    assert!(
        shares
            .iter()
            .all(|s| s.state == State::Unsaved && s.file.is_none())
    );
}

#[test]
fn every_way_to_write_an_export_is_understood() {
    let text = "/a -rw,async one two(ro) \\\n  @team(no_root_squash,sec=krb5:krb5p)\n/b\n/c (rw)\n";
    let shares = nfs::shares(&saved(&[(EXPORTS, text)]), "");
    assert_eq!(
        access(&shares[0]),
        [("one", true), ("two", false), ("@team", true)]
    );
    assert_eq!(access(&shares[1]), [("*", false)]);
    assert_eq!(access(&shares[2]), [("*", true)]);
    let state = |saved_as: &str, active: &str| {
        let shares = nfs::shares(&saved(&[(EXPORTS, saved_as)]), active);
        shares[0].state
    };
    // The options of a client count after the defaults of the line.
    let line = "/a -async,no_root_squash,all_squash *(sync,root_squash,no_all_squash)\n";
    assert_eq!(state(line, "/a\t*(ro)\n"), State::Active);
    let twice = "/a *(sec=sys:krb5:sys)\n";
    assert_eq!(state(twice, "/a\t*(ro,sec=sys:krb5)\n"), State::Active);
    assert_eq!(state(twice, "/a\t*(ro,sec=sys)\n"), State::Inactive);
    // The table of the server escapes what the file quotes.
    let quoted = "\"/a#b\" *(ro) # not \"/c\"\n";
    assert_eq!(state(quoted, "/a\\043b\t*(ro)\n"), State::Active);
    let around = "\"/a b\" *(ro) # \"/c\"\n";
    assert_eq!(state(around, "/a\\040b\t*(ro)\n"), State::Active);
    // The server lists the full name of a host.
    let shares = nfs::shares(
        &saved(&[(EXPORTS, "/a nas(ro)\n")]),
        "/a\tnas.lan(ro,sync)\n",
    );
    assert_eq!((shares.len(), shares[0].state), (1, State::Active));
    let files = saved(&[(EXPORTS, "/a nas(ro) other(ro)\n")]);
    assert_eq!(
        nfs::shares(&files, "/a\tnas.lan(ro)\n")[0].state,
        State::Inactive
    );
    // Options that change who may do what make it another export.
    for option in [
        "async",
        "no_root_squash",
        "all_squash",
        "crossmnt",
        "sec=krb5",
    ] {
        let files = saved(&[(EXPORTS, &format!("/a *(ro,{option})\n"))]);
        assert_eq!(
            nfs::shares(&files, "/a\t*(ro)\n")[0].state,
            State::Inactive,
            "{option}"
        );
        let active = format!("/a\t*(ro,{option})\n");
        assert_eq!(
            nfs::shares(&files, &active)[0].state,
            State::Active,
            "{option}"
        );
    }
}

#[test]
fn words_escapes_and_comments_end_where_exportfs_ends_them() {
    // `xgettok` and `xskip` of nfs-utils 3.2.1.
    let text = "/a\u{a0}b *(ro)\n/a\\+12 *(ro)\n/a#b *(ro) # all\n# no\\\n/c *(ro)\n";
    let shares = nfs::shares(&saved(&[(EXPORTS, text)]), "");
    let paths: Vec<_> = shares.iter().map(|share| share.path.as_str()).collect();
    assert_eq!(paths, ["/a\u{a0}b", "/a\\+12", "/a#b", "/c"]);
    assert!(shares.iter().all(|share| access(share) == [("*", false)]));
}

#[test]
fn the_same_export_in_zinos_file_and_another_is_a_conflict() {
    let twice = saved(&[
        (EXPORTS, "/srv/media 10.20.0.0/24(rw)\n"),
        (OWN_EXPORTS, MEDIA),
    ]);
    let shares = nfs::shares(&twice, ETAB);
    assert!(shares[..2].iter().all(|s| s.origin == Origin::Conflict));
    // Another client of the same path is not one, nor are two files of others.
    let beside = saved(&[(EXPORTS, "/srv/media 10.1.1.1(rw)\n"), (OWN_EXPORTS, MEDIA)]);
    let origins = nfs::shares(&beside, "")
        .iter()
        .map(|s| s.origin)
        .collect::<Vec<_>>();
    assert_eq!(origins, [Origin::External, Origin::Managed]);
    let others = saved(&[(EXPORTS, MEDIA), ("/etc/exports.d/zfs.exports", MEDIA)]);
    let origins = nfs::shares(&others, "")
        .iter()
        .map(|s| s.origin)
        .collect::<Vec<_>>();
    assert_eq!(origins, [Origin::External, Origin::OpenZfs]);
}

const SAMBA: &str = "# Global parameters
[global]
\tmap to guest = Bad User

[homes]
\tbrowseable = No
\tcomment = Home Directories
\tvalid users = %S

[printers]
\tpath = /var/tmp
\tprintable = Yes

[print$]
\tpath = /var/lib/samba/printers

[docs]
\tpath = /srv/docs
\tread only = No
\troot preexec = /usr/bin/mountpoint -q /srv/docs
\troot preexec close = Yes
\tvalid users = anna, \"DOM\\two words\" @staff
\tread list = @staff

[open]
\tguest ok = Yes
\tpath = /srv/open
\twrite list = anna
";

#[test]
fn samba_shares_name_who_may_do_what() {
    let shares = smb::shares(SAMBA, "", true);
    let names: Vec<_> = shares.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["homes", "docs", "open"]);
    let docs = [("anna", true), ("DOM\\two words", true), ("@staff", false)];
    assert_eq!(access(&shares[1]), docs);
    assert!(shares[1].guarded && !shares[2].guarded);
    let open = [
        ("guests", false),
        ("all SMB accounts", false),
        ("anna", true),
    ];
    assert_eq!(access(&shares[2]), open);
    assert!(shares.iter().all(|s| s.origin == Origin::External));
    assert!(shares.iter().all(|s| s.state == State::Active));
    // Without the second line a failed check does not end the connection.
    let half = "[half]\n   path = /srv\n   root preexec = /usr/bin/mountpoint -q /srv\n";
    assert!(!smb::shares(half, "", true)[0].guarded);
    let full = format!("{half}   root preexec close = yes\n");
    assert!(smb::shares(&full, "", true)[0].guarded);
    let stopped = smb::shares(SAMBA, "", false);
    assert!(stopped.iter().all(|s| s.state == State::Inactive));
}

#[test]
fn zinos_samba_file_decides_what_is_managed() {
    let share = |name: &str, who: &str| samba::SmbShare {
        name: name.into(),
        path: format!("/srv/{name}"),
        accounts: vec![Access {
            who: who.into(),
            write: true,
        }],
        ..samba::SmbShare::default()
    };
    let own = |who| samba::write_shares(&[share("later", "ben"), share("Open", who)]);
    let effective = samba::write_shares(&[share("open", "anna")]).replace("/open", "/Open");
    let seen = |own: &str| {
        let shares = smb::shares(&effective, own, true);
        assert!(
            shares
                .iter()
                .all(|s| s.file.is_some() == (s.origin != Origin::Conflict))
        );
        let seen = shares.iter().map(|s| (s.origin, s.state));
        <[_; 2]>::try_from(seen.collect::<Vec<_>>()).unwrap()
    };
    // Without the include Samba does not know the second one.
    let both = |origin| [(origin, State::Active), (origin, State::Inactive)];
    assert_eq!(seen(&own("anna")), both(Origin::Managed));
    let edited = format!("{}# my own line\n", own("anna"));
    assert_eq!(seen(&edited), both(Origin::Edited));
    assert_eq!(seen(&own("ben"))[0].0, Origin::Conflict);
    let moved = own("anna").replace("/srv/Open", "/srv/other");
    assert_eq!(seen(&moved)[0].0, Origin::Conflict);
}

#[test]
fn a_path_belongs_to_the_closest_filesystem() {
    let datasets = BTreeMap::from([
        ("rpool".into(), filesystem("/", true)),
        ("tank".into(), filesystem("/srv", true)),
        ("tank/media".into(), filesystem("/srv/media", false)),
        ("tank/copy".into(), filesystem("/srv/media", true)),
        ("tank/none".into(), filesystem("none", false)),
    ]);
    let native = BTreeMap::new();
    let holder = |path| holder(&datasets, &native, path);
    assert_eq!(holder("/srv/media/films"), Some(("tank/copy".into(), true)));
    assert_eq!(holder("/srv/media-old"), Some(("tank".into(), true)));
    assert_eq!(holder("/home"), Some(("rpool".into(), true)));
    assert_eq!(super::holder(&BTreeMap::new(), &native, "/srv"), None);
    let parent = Sharing {
        mountable: false,
        ..protected()
    };
    let native = BTreeMap::from([("tank".into(), parent)]);
    let found = super::holder(&datasets, &native, "/srv/other");
    assert_eq!(found, Some(("rpool".into(), true)));
}

fn export(path: &str, clients: &[(&str, bool)]) -> Export {
    let clients = clients.iter().map(|(who, write)| Access {
        who: (*who).into(),
        write: *write,
    });
    Export {
        path: path.into(),
        clients: clients.collect(),
        asynchronous: false,
        trust_root: false,
        descendants: false,
    }
}

fn wanted(exports: &[Export]) -> Changes {
    let exports = exports.iter();
    exports
        .map(|e| (e.path.clone(), Some(e.clone().into())))
        .collect()
}

/// Not shared by OpenZFS, and without rights for files of clients.
fn protected() -> Sharing {
    Sharing {
        nfs: "off".into(),
        smb: "off".into(),
        mountable: true,
        programs: false,
        protected: true,
    }
}

/// A host whose server offers what `files` say, plus `extra`.
struct Host {
    files: Files,
    datasets: BTreeMap<String, Dataset>,
    native: BTreeMap<String, Sharing>,
}

impl Host {
    fn new(files: &[(&str, &str)], active: &str) -> Self {
        let datasets = [
            ("tank", "/srv", true),
            ("tank/docs", "/srv/docs", true),
            ("tank/locked", "/srv/locked", false),
            ("tank/media", "/srv/media", true),
        ];
        let datasets = datasets.map(|(n, at, mounted)| (n.to_owned(), filesystem(at, mounted)));
        let native = datasets.iter().map(|(name, _)| (name.clone(), protected()));
        Self {
            native: native.collect(),
            files: Files {
                exports: Ok(saved(files)),
                active: Ok(active.into()),
                own_shares: Ok(String::new()),
                smbd_runs: false,
                avahi_runs: false,
                nfsd_runs: true,
                ..Files::default()
            },
            datasets: datasets.into(),
        }
    }

    fn plan(&self, changes: &Changes) -> Result<ExportPlan, Refused> {
        let reading = Reading {
            files: &self.files,
            datasets: &self.datasets,
            native: &self.native,
        };
        ExportPlan::inspect(&reading, changes)
    }

    fn refusal(&self, changes: &Changes) -> String {
        match self.plan(changes) {
            Err(Refused::Wanted(why)) => why,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn the_own_file_is_read_back_only_as_it_was_written() {
    let mut second = export("/srv/with space", &[("*.lan", true), ("fd00::/64", false)]);
    second.asynchronous = true;
    second.trust_root = true;
    second.descendants = true;
    let exports = [export("/srv/media", &[("10.20.0.0/24", false)]), second];
    let text = write_exports(&exports);
    let lines: Vec<_> = text.lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "/srv/media 10.20.0.0/24(ro,sync,root_squash,sec=sys,no_subtree_check,mountpoint)",
            "/srv/with\\040space *.lan(rw,async,no_root_squash,sec=sys,no_subtree_check,mountpoint,crossmnt) \
             fd00::/64(ro,async,no_root_squash,sec=sys,no_subtree_check,mountpoint,crossmnt)",
        ]
    );
    let own = |text: &str| own_exports(&saved(&[(EXPORTS, "/srv *(ro)\n"), (OWN_EXPORTS, text)]));
    assert_eq!(own(&text).as_deref(), Some(&exports[..]));
    assert_eq!(own(""), Some(vec![]));
    assert_eq!(own(&write_exports(&[])), Some(vec![]));
    assert_eq!(own_exports(&[]), Some(vec![]));
    for foreign in [
        format!("{text}# mine\n"),
        text.replace("(ro,sync", "(ro,insecure,sync"),
        text.replace("(ro,sync", "(ro"),
        text.replace(" fd00::/64(ro,async", " fd00::/64(ro,sync"),
        text.trim_end().into(),
        write_exports(&[exports[1].clone(), exports[0].clone()]),
        write_exports(&[exports[0].clone(), exports[0].clone()]),
        write_exports(&[export("/srv/media", &[("10.20.0.5/24", false)])]),
    ] {
        assert_eq!(own(&foreign), None, "{foreign}");
    }
}

#[test]
fn a_plan_holds_the_whole_difference() {
    let old = export("/srv/media", &[("10.20.0.0/24", false)]);
    let own = write_exports(std::slice::from_ref(&old));
    let host = Host::new(
        &[(EXPORTS, "/opt 10.1.0.1(rw)\n"), (OWN_EXPORTS, &own)],
        "/srv/media\t10.20.0.0/24(ro,sync,mountpoint)\n/tmp\t10.1.0.2(rw)\n",
    );
    let new = export("/srv/media", &[("10.20.0.0/24", true)]);
    let docs = export("/srv/docs", &[("nas.lan", false)]);
    let changes = wanted(&[new.clone(), docs.clone()]);
    let plan = host.plan(&changes).unwrap();
    assert_eq!(plan.before, std::slice::from_ref(&old));
    assert_eq!(plan.after, [docs.clone(), new.clone()]);
    assert_eq!(plan.changes(), changes);
    let datasets: Vec<_> = plan.datasets.iter().collect();
    let names: Vec<_> = datasets
        .iter()
        .map(|(path, target)| (path.as_str(), target.name.as_str(), target.guid.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("/srv/docs", "tank/docs", "1"),
            ("/srv/media", "tank/media", "1")
        ]
    );
    assert_eq!(
        plan.activated,
        ["/opt for 10.1.0.1 (rw), from /etc/exports"]
    );
    assert_eq!(plan.ended, ["/tmp for 10.1.0.2 (rw)"]);
    assert_eq!(
        plan.difference(),
        [
            format!("+ {}", docs.line()),
            format!("- {}", old.line()),
            format!("+ {}", new.line()),
        ]
    );
    // What is already saved is no change.
    assert_eq!(host.plan(&wanted(&[old])), Err(Refused::Unchanged));
    assert_eq!(host.plan(&Changes::new()), Err(Refused::Unchanged));
    let gone = Changes::from([("/srv/docs".into(), None)]);
    assert_eq!(host.plan(&gone), Err(Refused::Unchanged));
    // A stopped server loads every file when it starts, not because of this change.
    let mut stopped = host;
    stopped.files.nfsd_runs = false;
    let plan = stopped.plan(&changes).unwrap();
    assert!(plan.activated.is_empty() && plan.ended.is_empty());
}

#[test]
fn an_own_export_that_is_not_loaded_is_no_side_effect() {
    let own = write_exports(&[export("/srv/media", &[("10.20.0.5", false)])]);
    let host = Host::new(&[(OWN_EXPORTS, &own)], "");
    let docs = wanted(&[export("/srv/docs", &[("10.20.0.5", false)])]);
    let plan = host.plan(&docs).unwrap();
    assert!(plan.activated.is_empty(), "{:?}", plan.activated);
}

#[test]
fn only_a_mounted_filesystem_without_another_export_can_be_shared() {
    let mut host = Host::new(&[(EXPORTS, "/srv/docs 10.1.0.1(rw)\n")], "");
    let any = &[("*", false)][..];
    let refusal = |host: &Host, path| host.refusal(&wanted(&[export(path, any)]));
    for path in ["/srv/media/films", "/nowhere"] {
        let why = format!("No filesystem is mounted at {path}.");
        assert_eq!(refusal(&host, path), why);
    }
    assert_eq!(
        refusal(&host, "/srv/locked"),
        "No filesystem is mounted at /srv/locked. Mount tank/locked there first with `zfs mount tank/locked` as root."
    );
    assert_eq!(
        refusal(&host, "/srv/docs"),
        "/etc/exports already exports /srv/docs."
    );
    let on = Sharing {
        nfs: "on".into(),
        ..protected()
    };
    host.native.insert("tank/media".into(), on);
    assert!(refusal(&host, "/srv/media").contains("zfs set sharenfs=off tank/media"));
    host.native.get_mut("tank/media").unwrap().nfs = "off".into();
    assert!(host.plan(&wanted(&[export("/srv/media", any)])).is_ok());
    let other = Changes::from([("/srv".into(), Some(export("/srv/media", any).into()))]);
    assert_eq!(host.refusal(&other), "The export names another path.");
}

#[test]
fn an_export_can_end_after_its_filesystem_is_gone() {
    let gone = [
        export("/srv/gone", &[("*", false)]),
        export("/srv/locked", &[("*", false)]),
    ];
    let host = Host::new(&[(OWN_EXPORTS, &write_exports(&gone))], "");
    let end = Changes::from([("/srv/gone".into(), None), ("/srv/locked".into(), None)]);
    let plan = host.plan(&end).unwrap();
    assert!(plan.after.is_empty());
    let datasets: Vec<_> = plan.datasets.values().map(|t| t.name.as_str()).collect();
    assert_eq!(datasets, ["tank/locked"]);
}

#[test]
fn unreadable_or_foreign_files_allow_no_plan() {
    let changes = wanted(&[export("/srv/media", &[("*", false)])]);
    let mut host = Host::new(&[(OWN_EXPORTS, "/srv/media *(ro)\n")], "");
    assert_eq!(host.plan(&changes), Err(Refused::Foreign));
    host.files.exports = Err(ReadError::Denied);
    assert_eq!(host.plan(&changes), Err(Refused::Read(ReadError::Denied)));
    host.files.exports = Ok(Vec::new());
    host.files.active = Err(ReadError::Truncated);
    assert_eq!(
        host.plan(&changes),
        Err(Refused::Read(ReadError::Truncated))
    );
}

#[test]
fn clients_have_one_spelling() {
    let host = Host::new(&[], "");
    let plan = |who: &[&str]| {
        let clients: Vec<_> = who.iter().map(|who| (*who, false)).collect();
        host.plan(&wanted(&[export("/srv/media", &clients)]))
    };
    for who in [
        "*",
        "10.20.0.5",
        "10.20.0.0/24",
        "10.20.0.5/32",
        "128.0.0.0/1",
        "fd00::5",
        "fd00::/64",
        "fd00::5/128",
        "nas",
        "nas-2.lan",
        "*.lan",
        "3com.lan",
    ] {
        assert!(plan(&[who]).is_ok(), "{who}");
    }
    for (who, why) in [
        (
            "10.20.0.5/24",
            "The network of 10.20.0.5/24 is 10.20.0.0/24.",
        ),
        ("fd00::5/64", "The network of fd00::5/64 is fd00::/64."),
        (
            "10.20.0.0/024",
            "The network of 10.20.0.0/024 is 10.20.0.0/24.",
        ),
        ("0.0.0.0/0", "0.0.0.0/0 has no valid prefix length."),
        ("10.20.0.0/33", "10.20.0.0/33 has no valid prefix length."),
        ("fd00::/129", "fd00::/129 has no valid prefix length."),
        ("FD00::5", "Write fd00::5 instead of FD00::5."),
        (
            "10.20.0.300",
            "10.20.0.300 is not an address, a network or a host name.",
        ),
        ("", " is not an address, a network or a host name."),
        ("a b", "a b is not an address, a network or a host name."),
        (
            "a(rw)",
            "a(rw) is not an address, a network or a host name.",
        ),
        ("-a", "-a is not an address, a network or a host name."),
        ("a..b", "a..b is not an address, a network or a host name."),
        (
            "@staff",
            "@staff is not an address, a network or a host name.",
        ),
        (
            "a\n/ *",
            "a\\n/ * is not an address, a network or a host name.",
        ),
        ("a/24", "a/24 is not an address, a network or a host name."),
    ] {
        assert_eq!(plan(&[who]), Err(Refused::Wanted(why.into())), "{who:?}");
    }
    let long = format!("{}.lan", "a".repeat(250));
    assert!(plan(&[&long]).is_err());
    assert!(plan(&[&long[1..]]).is_ok());
    let refusal = |who: &[&str]| match plan(who) {
        Err(Refused::Wanted(why)) => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(refusal(&["nas", "nas"]), "nas is listed twice.");
    assert_eq!(refusal(&[]), "Name at least one host or network.");
}

#[test]
fn a_path_that_a_file_cannot_hold_is_refused() {
    let mut host = Host::new(&[], "");
    for path in [
        "/srv/a\"b",
        "/srv/a\\b",
        "/srv/a%b",
        "/srv/a#b",
        "/srv/a\nb",
        "legacy",
    ] {
        host.datasets
            .insert("tank/odd".into(), filesystem(path, true));
        let why = host.refusal(&wanted(&[export(path, &[("*", false)])]));
        assert!(
            why.contains("characters that an export cannot hold"),
            "{why}"
        );
    }
}

#[test]
fn a_result_counts_only_if_the_server_offers_exactly_the_plan() {
    let old = export("/srv/docs", &[("10.1.0.1", false), ("10.1.0.2", false)]);
    let own = write_exports(std::slice::from_ref(&old));
    let host = Host::new(&[(OWN_EXPORTS, &own)], "");
    let new = [
        export("/srv/docs", &[("10.1.0.1", true)]),
        export("/srv/media", &[("nas", false)]),
    ];
    let plan = host.plan(&wanted(&new)).unwrap();
    let before = host.files.clone();
    let after = |active: &str, other: &str| {
        let own = write_exports(&plan.after);
        let host = Host::new(&[(EXPORTS, other), (OWN_EXPORTS, &own)], active);
        plan.refused(&before, &host.files).unwrap()
    };
    let docs = "/srv/docs\t10.1.0.1(rw,sync,mountpoint)\n";
    let media = "/srv/media\tnas.lan(ro,sync,mountpoint)\n";
    let both = format!("{docs}{media}");
    assert!(after(&both, "").is_empty());
    assert_eq!(after(docs, ""), ["/srv/media for nas"]);
    let reads = both.replace("(rw", "(ro");
    assert_eq!(after(&reads, ""), ["/srv/docs for 10.1.0.1"]);
    let still = format!("{both}/srv/docs\t10.1.0.2(ro,sync,mountpoint)\n");
    assert_eq!(after(&still, ""), ["/srv/docs for 10.1.0.2"]);
    // Another file may go on to export the same.
    assert!(after(&still, "/srv/docs 10.1.0.2(ro)\n").is_empty());

    // An export whose host is unknown by now stops no other change.
    let only = host.plan(&wanted(&new[1..])).unwrap();
    let own = write_exports(&only.after);
    let now = Host::new(&[(OWN_EXPORTS, &own)], media).files;
    assert_eq!(only.refused(&before, &now), Ok(Vec::new()));
    let worked = Host::new(&[], "/srv/docs\t10.1.0.1(ro,sync,mountpoint)\n").files;
    let lost = Ok(vec!["/srv/docs for 10.1.0.1".into()]);
    assert_eq!(only.refused(&worked, &now), lost);

    let mut unreadable = host.files.clone();
    unreadable.active = Err(ReadError::Denied);
    assert_eq!(plan.refused(&before, &unreadable), Err(ReadError::Denied));
}

#[test]
fn the_former_state_counts_as_restored_only_with_file_and_server() {
    let old = export("/srv/docs", &[("nas", false)]);
    let own = write_exports(std::slice::from_ref(&old));
    let active = "/srv/docs\tnas.lan(ro,sync,mountpoint)\n";
    let host = Host::new(&[(OWN_EXPORTS, &own)], active);
    let new = [
        export("/srv/docs", &[("nas", true)]),
        export("/srv/media", &[("nas", true)]),
    ];
    let plan = host.plan(&wanted(&new)).unwrap();
    let restored = |former: &str, file: &str, now: &str| {
        let former = Host::new(&[(OWN_EXPORTS, &own)], former).files;
        plan.restored(&former, &Host::new(&[(OWN_EXPORTS, file)], now).files)
    };
    assert!(restored(active, &own, active));
    // It was only saved before, and loading it activated it.
    assert!(restored("", &own, active));
    let elsewhere = format!("{active}/opt\t*(rw)\n");
    assert!(restored(active, &own, &elsewhere));
    for now in [
        "",
        &active.replace("(ro", "(rw"),
        &format!("{active}/srv/media\tnas.lan(rw,sync,mountpoint)\n"),
        &format!("{active}/srv/docs\tnasty.lan(ro,sync,mountpoint)\n"),
    ] {
        assert!(!restored(active, &own, now), "{now}");
    }
    assert!(!restored(active, &write_exports(&plan.after), active));
    let mut unreadable = host.files.clone();
    unreadable.exports = Err(ReadError::Denied);
    assert!(!plan.restored(&host.files, &unreadable));
    assert!(!plan.restored(
        &Files {
            active: Err(ReadError::Denied),
            ..host.files.clone()
        },
        &host.files
    ));
}

#[test]
fn a_filesystem_in_the_own_file_counts_as_exported() {
    let own = write_exports(&[export("/srv/media", &[("*", false)])]);
    let mut host = Host::new(&[(EXPORTS, "/srv/docs *(ro)\n"), (OWN_EXPORTS, &own)], "");
    let is = |host: &Host, name| exported(&host.files, &host.datasets, name);
    assert!(is(&host, "tank/media"));
    for name in ["tank/docs", "tank", "tank/missing"] {
        assert!(!is(&host, name), "{name}");
    }
    host.files.exports = Err(ReadError::Denied);
    assert!(is(&host, "tank/docs"));
}

#[test]
fn a_writable_export_takes_the_rights_from_files_of_clients() {
    let open = Sharing {
        programs: true,
        protected: false,
        ..protected()
    };
    // A mounted child only follows its parent after it was mounted again.
    let inherited = Sharing {
        protected: false,
        ..protected()
    };
    let mut host = Host::new(&[], "");
    host.native = BTreeMap::from([
        ("tank".into(), open.clone()),
        ("tank/docs".into(), inherited),
        ("tank/locked".into(), open.clone()),
        ("tank/media".into(), protected()),
    ]);
    let any = &[("*", true)][..];
    let offer = |path, clients: &[(&str, bool)], descendants, programs| {
        let export = Export {
            descendants,
            ..export(path, clients)
        };
        Changes::from([(path.to_owned(), Some(Offer { export, programs }))])
    };
    let settings = |plan: &ExportPlan| {
        let all = plan.settings.iter();
        all.map(|(name, on)| (name.clone(), *on))
            .collect::<Vec<_>>()
    };
    let off =
        |names: &[&str]| -> Vec<_> { names.iter().map(|n| ((*n).to_owned(), false)).collect() };

    let plan = host.plan(&offer("/srv", any, true, false)).unwrap();
    // Nothing offers the locked one, and the last is as it should be.
    assert_eq!(settings(&plan), off(&["tank", "tank/docs"]));
    assert_eq!(
        plan.commands(),
        [[
            "set",
            "--",
            "setuid=off",
            "devices=off",
            "tank",
            "tank/docs"
        ]]
    );
    assert_eq!(host.plan(&plan.changes()), Ok(plan.clone()));
    assert!(!plan.settled(&host.native));
    let now = BTreeMap::from(["tank", "tank/docs"].map(|name| (name.to_owned(), protected())));
    assert!(plan.settled(&now));
    assert!(!plan.settled(&BTreeMap::new()));

    let plan = host.plan(&offer("/srv", any, false, false)).unwrap();
    assert_eq!(settings(&plan), off(&["tank"]));
    // Who only reads leaves nothing behind.
    let plan = host.plan(&offer("/srv", &[("*", false)], true, true));
    let plan = plan.unwrap();
    assert!(plan.settings.is_empty() && plan.programs.is_empty());
    assert!(plan.commands().is_empty() && plan.settled(&BTreeMap::new()));

    // On request they stay, or come back.
    let plan = host.plan(&offer("/srv", any, false, true)).unwrap();
    assert!(plan.settings.is_empty());
    assert_eq!(plan.programs, BTreeMap::from([("/srv".into(), true)]));
    assert_eq!(host.plan(&plan.changes()), Ok(plan));
    let plan = host.plan(&offer("/srv/media", any, false, true)).unwrap();
    assert_eq!(
        plan.commands(),
        [["set", "--", "setuid=on", "devices=on", "tank/media"]]
    );
    assert!(!plan.settled(&host.native));
    assert!(plan.settled(&BTreeMap::from([("tank/media".into(), open)])));
}

#[test]
fn a_saved_export_can_gain_and_lose_its_protection() {
    let saved = export("/srv/media", &[("*", true)]);
    let own = write_exports(std::slice::from_ref(&saved));
    let mut host = Host::new(&[(OWN_EXPORTS, &own)], "");
    let offer = |programs| {
        let export = saved.clone();
        Changes::from([("/srv/media".into(), Some(Offer { export, programs }))])
    };
    assert_eq!(host.plan(&offer(false)), Err(Refused::Unchanged));
    let plan = host.plan(&offer(true)).unwrap();
    assert_eq!((&plan.before, plan.changes()), (&plan.after, offer(true)));
    assert!(plan.difference().is_empty());
    assert_eq!(plan.datasets["/srv/media"].name, "tank/media");

    let media = host.native.get_mut("tank/media").unwrap();
    (media.programs, media.protected) = (true, false);
    assert_eq!(host.plan(&offer(true)), Err(Refused::Unchanged));
    let plan = host.plan(&offer(false)).unwrap();
    assert_eq!(
        plan.settings,
        BTreeMap::from([("tank/media".into(), false)])
    );
    assert_eq!(host.plan(&plan.changes()), Ok(plan));
}

#[test]
fn two_exports_cannot_disagree_about_one_filesystem() {
    let mut host = Host::new(&[], "");
    let mut parent = export("/srv", &[("*", true)]);
    parent.descendants = true;
    let child = export("/srv/media", &[("*", true)]);
    let wanted = |on| {
        let child = Offer {
            export: child.clone(),
            programs: on,
        };
        Changes::from([
            ("/srv".into(), Some(parent.clone().into())),
            ("/srv/media".into(), Some(child)),
        ])
    };
    // The default on every host: what one of them wants is so already.
    for name in ["tank", "tank/docs", "tank/media"] {
        let now = host.native.get_mut(name).unwrap();
        (now.programs, now.protected) = (true, false);
    }
    assert_eq!(
        host.refusal(&wanted(true)),
        "Two exports offer tank/media, and only one of them allows setuid programs and device files."
    );
    assert!(host.plan(&wanted(false)).is_ok());
}

fn effects(lost: &[Lost]) -> Vec<(&str, bool)> {
    let lost = lost.iter();
    lost.map(|l| (l.setting.as_str(), l.protects)).collect()
}

#[test]
fn an_export_of_another_file_names_what_zino_does_not_write() {
    let text = "/srv/docs *(ro)\n/srv/media -async,no_wdelay 10.20.0.5(rw,no_root_squash) \\\n  \
                10.20.0.6(ro,all_squash,anonuid=1000,mountpoint) # mine\n";
    let mut host = Host::new(&[(EXPORTS, text)], "");
    let found = |host: &Host, path| {
        let reading = Reading {
            files: &host.files,
            datasets: &host.datasets,
            native: &host.native,
        };
        foreign_export(&reading, path)
    };
    let media = found(&host, "/srv/media").unwrap();
    let mut expected = export("/srv/media", &[("10.20.0.5", true), ("10.20.0.6", false)]);
    // Both clients agree on this, but not on root.
    expected.asynchronous = true;
    assert_eq!(media.share, expected);
    assert_eq!(
        effects(&media.lost),
        [
            ("no_root_squash for 10.20.0.5", false),
            ("no_wdelay for 10.20.0.5", false),
            ("all_squash for 10.20.0.6", true),
            ("anonuid=1000 for 10.20.0.6", false),
            ("no_wdelay for 10.20.0.6", false),
        ]
    );
    let lines = Removal::Lines {
        file: EXPORTS.into(),
        lines: vec![text.split_once('\n').unwrap().1.trim_end().into()],
    };
    assert_eq!(media.remove, [lines]);

    // Nothing is lost here, and nothing at all is there for the others.
    assert_eq!(found(&host, "/srv/docs").unwrap().lost, []);
    for path in ["/srv", "/srv/locked", "/srv/media/films"] {
        assert_eq!(found(&host, path), None, "{path}");
    }
    let own = write_exports(&[expected]);
    assert_eq!(
        found(&Host::new(&[(OWN_EXPORTS, &own)], ""), "/srv/media"),
        None
    );

    // Two files for one client: the first counts, and both have to go.
    let twice = [
        (EXPORTS, "/srv/media *(ro,async,crossmnt)\n"),
        ("/etc/exports.d/b.exports", "/srv/media *(rw) nas(ro)\n"),
    ];
    let twice = found(&Host::new(&twice, ""), "/srv/media").unwrap();
    assert_eq!(
        twice.share,
        export("/srv/media", &[("*", false), ("nas", false)])
    );
    assert_eq!(twice.remove.len(), 2);
    let settings = effects(&twice.lost);
    assert_eq!(
        settings,
        [("async for *", false), ("crossmnt for *", false)]
    );

    let on = |nfs: &str| Sharing {
        programs: false,
        protected: true,
        nfs: nfs.into(),
        smb: "off".into(),
        mountable: true,
    };
    host.native.insert("tank".into(), on("on"));
    host.native.insert("tank/docs".into(), on("on"));
    host.native.insert("tank/media".into(), on("ro"));
    let whole = found(&host, "/srv").unwrap();
    assert_eq!(whole.share, export("/srv", &[]));
    assert_eq!(effects(&whole.lost), [("sharenfs", false)]);
    let property = Removal::Property {
        command: "zfs set sharenfs=off tank".into(),
        below: vec!["tank/docs".into()],
    };
    assert_eq!(whole.remove, [property]);
    let line = "/srv *(sec=sys,rw,crossmnt,no_root_squash,no_subtree_check,mountpoint)\n";
    host.files.exports = Ok(saved(&[(ZFS_EXPORTS, line)]));
    let whole = found(&host, "/srv").unwrap();
    let share = &whole.share;
    assert!(share.descendants && share.trust_root && !share.asynchronous);
    assert_eq!((whole.lost, whole.remove.len()), (vec![], 1));
    // A file that OpenZFS left behind has nothing for anyone to remove.
    host.native.clear();
    assert_eq!(found(&host, "/srv"), None);
}

#[test]
fn each_lost_export_option_says_whether_it_protected_something() {
    let lost = |options: &str| {
        let text = format!("/srv/media nas({options})\n");
        let host = Host::new(&[(EXPORTS, &text)], "");
        let reading = Reading {
            files: &host.files,
            datasets: &host.datasets,
            native: &host.native,
        };
        let found = foreign_export(&reading, "/srv/media").unwrap();
        found.lost.iter().map(|l| l.protects).collect::<Vec<_>>()
    };
    for kept in [
        "rw,async,no_root_squash,crossmnt,subtree_check",
        "sec=sys,secure,hide,mp=/srv,anonuid=65534,anongid=65534,xprtsec=none",
    ] {
        assert!(lost(kept).is_empty(), "{kept}");
    }
    for harmless in [
        "sec=krb5:sys",
        "insecure",
        "nohide",
        "fsid=0",
        "fsid=root",
        "fsid=7",
        "anongid=100",
    ] {
        assert_eq!(lost(harmless), [false], "{harmless}");
    }
    for protects in ["sec=krb5p", "xprtsec=mtls", "all_squash", "something=new"] {
        assert_eq!(lost(protects), [true], "{protects}");
    }
    let text = |option| export_effect_text(option);
    assert_ne!(text("fsid=0"), text("fsid=7"));
    assert_eq!(text("fsid=0"), text("fsid=root"));
    // What Zino knows says more than that it does not know it.
    for known in ["sec=krb5p", "xprtsec=mtls", "all_squash"] {
        assert_ne!(text(known), text("something=new"), "{known}");
    }
}

fn export_effect_text(option: &str) -> String {
    let text = format!("/srv/media nas({option})\n");
    let host = Host::new(&[(EXPORTS, &text)], "");
    let reading = Reading {
        files: &host.files,
        datasets: &host.datasets,
        native: &host.native,
    };
    let found = foreign_export(&reading, "/srv/media").unwrap();
    found.lost[0].effect.clone()
}
