use super::nfsd::{
    Configured, NFS_CONF, NfsClient, NfsSettings, NfsSettingsPlan, NfsVersion, OWN_NFS_CONF,
    own_settings,
};
use super::{Files, Refused};
use crate::zpool::ReadError;

use NfsVersion::{V3, V4_0, V4_1, V4_2};

const LATER: &str = "/etc/nfs.conf.d/zz.conf";

fn settings(threads: u32, versions: &[NfsVersion]) -> NfsSettings {
    NfsSettings {
        threads,
        versions: versions.iter().copied().collect(),
    }
}

fn saved(files: &[(&str, &str)]) -> Vec<(String, String)> {
    let files = files.iter();
    files.map(|(p, t)| (p.to_string(), t.to_string())).collect()
}

#[test]
fn the_kernel_names_4_0_only_when_it_is_off() {
    let running = |versions| NfsSettings::running(versions, "16\n");
    for (versions, on) in [
        ("+3 +4 +4.1 +4.2\n", &NfsVersion::ALL[..]),
        ("-3 +4 -4.0 +4.1 -4.2\n", &[V4_1]),
        ("+3 -4 -4.0 -4.1 -4.2\n", &[V3]),
        ("-3 +4 -4.1 -4.2\n", &[V4_0]),
        ("-2 +3 +4 +4.1 +4.2\n", &NfsVersion::ALL),
    ] {
        assert_eq!(running(versions), Some(settings(16, on)), "{versions}");
    }
    assert_eq!(running(""), None);
    assert_eq!(running("no versions"), None);
    assert_eq!(NfsSettings::running("+3", "many"), None);
}

#[test]
fn zinos_file_holds_five_settings_and_nothing_else() {
    let wanted = settings(8, &[V3, V4_2]);
    let text = "# Written by Zino. It does not touch this file after a change by hand.\n\
        [nfsd]\nthreads=8\nvers3=y\nvers4.0=n\nvers4.1=n\nvers4.2=y\n";
    assert_eq!(wanted.write(), text);
    let own = |text: &str| own_settings(&saved(&[(NFS_CONF, "[nfsd]\n"), (OWN_NFS_CONF, text)]));
    assert_eq!(own(text), Some(Some(wanted)));
    assert_eq!(own(""), Some(None));
    assert_eq!(own_settings(&[]), Some(None));
    for foreign in [
        text.replace("threads=8", "threads=0"),
        text.replace("threads=8", "threads=1025"),
        text.replace("vers4.0=n\n", ""),
        text.replace("=y", "=n"),
        format!("{text}port=2049\n"),
        format!("{text}[mountd]\nthreads=2\n"),
        "[nfsd]\n".into(),
    ] {
        assert_eq!(own(&foreign), None, "{foreign}");
    }
}

#[test]
fn the_last_file_with_a_setting_decides_about_it() {
    let files = saved(&[
        (
            NFS_CONF,
            "[mountd]\nthreads=3\n[nfsd]\n# threads=4\nthreads=5\nvers3=no # nobody\n",
        ),
        (OWN_NFS_CONF, "[NFSD]\n Threads = \"6\" \nvers4.1=off\n"),
        (LATER, "threads=7\n[nfsd \"other\"]\nthreads=8\n"),
    ]);
    let configured = Configured::read(&files);
    assert_eq!(configured.file("threads"), Some(OWN_NFS_CONF));
    assert_eq!(configured.file("vers3"), Some(NFS_CONF));
    assert_eq!(configured.file("vers4.2"), None);
    let all = settings(16, &NfsVersion::ALL);
    assert_eq!(all.clone().with(&configured), settings(6, &[V4_0, V4_2]));
    assert!(configured.allows(&settings(6, &[V4_0, V4_2])));
    assert!(configured.allows(&settings(6, &[V4_0])));
    assert!(!configured.allows(&settings(7, &[V4_0])));
    assert!(!configured.allows(&settings(6, &[V3])));
    // Nobody can tell what this value means, so it says nothing and allows nothing.
    let odd = Configured::read(&saved(&[(NFS_CONF, "[nfsd]\nthreads=6 7\nvers3=maybe\n")]));
    assert_eq!(all.clone().with(&odd), all);
    assert!(!odd.allows(&all));
}

#[test]
fn a_client_is_read_from_what_the_kernel_says() {
    let info = "clientid: 0x3168e346b2d6c6b\naddress: \"10.20.0.133:770\"\nstatus: confirmed\n\
        seconds from last renew: 1\nname: \"Linux NFSv4.2 client\"\nminor version: 2\n\
        Implementation name: \"Linux 6.12\"\ncallback address: \"10.20.0.133:0\"\n";
    let client = NfsClient::parse(info).unwrap();
    assert_eq!(client.address.to_string(), "10.20.0.133");
    assert_eq!(
        (client.minor, client.name.as_str()),
        (2, "Linux NFSv4.2 client")
    );
    let address = |address: &str| {
        let info = info.replace("10.20.0.133:770", address);
        NfsClient::parse(&info).map(|client| client.address.to_string())
    };
    assert_eq!(address("[fd00::1]:770").as_deref(), Some("fd00::1"));
    assert_eq!(address("[fe80::1%eth0]:770").as_deref(), Some("fe80::1"));
    assert_eq!(address("[::ffff:10.0.0.1]:1").as_deref(), Some("10.0.0.1"));
    assert_eq!(address("host:1"), None);
    for gone in [
        "",
        &info.replace("confirmed", "courtesy"),
        &info.replace("minor version: 2\n", ""),
        &info.replace("minor version: 2", "minor version: x"),
    ] {
        assert_eq!(NfsClient::parse(gone), None, "{gone}");
    }
    let long = info.replace("client\"", &format!("\u{e9}\u{7f}{}\"", "x".repeat(200)));
    let name = NfsClient::parse(&long).unwrap().name;
    assert!(
        name.len() == 100 && name.starts_with("Linux NFSv4.2 xxx"),
        "{name}"
    );
}

#[test]
fn new_settings_need_a_say_over_every_other_file() {
    let files = |conf: &[(&str, &str)]| Files {
        exports: Ok(Vec::new()),
        active: Ok(String::new()),
        nfsd_runs: true,
        nfs_conf: Ok(saved(conf)),
        ..Files::default()
    };
    let running = settings(16, &NfsVersion::ALL);
    let wanted = settings(8, &[V3, V4_1, V4_2]);
    let inspect = |files: &Files, wanted: &NfsSettings| {
        NfsSettingsPlan::inspect(files, &running, wanted.clone())
    };
    let refused = |conf: &[(&str, &str)], wanted: &NfsSettings| match inspect(&files(conf), wanted)
    {
        Err(Refused::Wanted(why)) => why,
        other => panic!("{other:?}"),
    };
    let plan = inspect(
        &files(&[(NFS_CONF, "[nfsd]\nthreads=4\nvers3=n\n")]),
        &wanted,
    )
    .unwrap();
    assert_eq!((&plan.before, &plan.after), (&running, &wanted));

    let threads = refused(&[(LATER, "[nfsd]\nthreads=9\n")], &wanted);
    assert!(
        threads.starts_with(&format!("{LATER} sets threads,")),
        "{threads}"
    );
    // Without a different value there is nothing to refuse.
    assert!(
        inspect(
            &files(&[(LATER, "[nfsd]\nthreads=8\nvers4.0=0\n")]),
            &wanted
        )
        .is_ok()
    );
    // Zino names every version, so this switch does not matter to it.
    let all = "[nfsd]\nvers4=n\n";
    for file in [NFS_CONF, LATER] {
        assert!(inspect(&files(&[(file, all)]), &wanted).is_ok());
        let configured = Configured::read(&saved(&[
            (file, all),
            (OWN_NFS_CONF, "[nfsd]\nvers4.1=y\n"),
        ]));
        assert_eq!(running.clone().with(&configured), settings(16, &[V3, V4_1]));
        assert_eq!(configured.file("vers4.2"), Some(file));
    }

    for (settings, words) in [
        (settings(8, &[]), "at least one version"),
        (settings(0, &[V3]), "between 1 and 1024"),
        (settings(1025, &[V3]), "between 1 and 1024"),
    ] {
        assert!(refused(&[], &settings).contains(words), "{words}");
    }
    assert!(inspect(&files(&[]), &settings(1024, &[V3])).is_ok());

    // Not yet in the files, or not yet in use, is a change as well.
    let same = |conf: &[(&str, &str)]| inspect(&files(conf), &running);
    assert_eq!(same(&[]), Err(Refused::Unchanged));
    assert!(same(&[(NFS_CONF, "[nfsd]\nthreads=4\n")]).is_ok());
    assert!(inspect(&files(&[(OWN_NFS_CONF, &wanted.write())]), &wanted).is_ok());

    let foreign = [(OWN_NFS_CONF, "[nfsd]\nthreads=8\n")];
    assert_eq!(inspect(&files(&foreign), &wanted), Err(Refused::Foreign));
    let stopped = Files {
        nfsd_runs: false,
        ..files(&[])
    };
    assert!(
        matches!(inspect(&stopped, &wanted), Err(Refused::Wanted(why)) if why.contains("not running"))
    );
    let unread = Files {
        nfs_conf: Err(ReadError::Denied),
        ..files(&[])
    };
    assert_eq!(
        inspect(&unread, &wanted),
        Err(Refused::Read(ReadError::Denied))
    );
}
