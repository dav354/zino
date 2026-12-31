//! What the NAS shares: a few of each origin, and one with a mistake.

use super::{Exports, Samba};
use std::net::IpAddr;

use zino_core::share::{EXPORTS, Files, NfsClient, NfsServer};

/// Set up by hand. `private` is locked, so its unguarded share shows an empty directory.
const SAMBA: &str = "\
[global]
\tserver role = standalone server

[photos]
\tpath = /srv/media/photos
\tvalid users = alex kim
\twrite list = alex

[music]
\tguest ok = Yes
\tpath = /srv/media/library/music

[private]
\tpath = /srv/media/private
\tread only = No
\tvalid users = kim
\tinclude = /etc/samba/zino.conf
";

/// One client with two sessions, and one that uses a share of someone else.
pub(super) const CONNECTIONS: &str = r#"{"tcons": {
    "1": {"service": "downloads", "machine": "10.20.0.15"},
    "2": {"service": "downloads", "machine": "10.20.0.15"},
    "3": {"service": "photos", "machine": "10.20.0.16"}
}}"#;

pub(super) const USERS: &str = "\
root:x:0:0:root:/root:/bin/bash
nobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin
alex:x:1000:1000::/home/alex:/bin/bash
kim:x:1001:1001::/home/kim:/bin/bash
";

pub(super) const GROUPS: &str = "\
root:x:0:
sudo:x:27:
alex:x:1000:
kim:x:1001:
family:x:1100:alex,kim
nogroup:x:65534:
";

const BY_HAND: &str = "\
/srv/media/library/films 10.20.0.0/24(ro,mountpoint)
/srv/media/projects 10.20.0.15(rw)
";

const SHARENFS: &str =
    "/srv/media/library/series 10.20.0.0/24(sec=sys,ro,no_subtree_check,mountpoint)\n";

/// `projects` was saved and never loaded, `exchange` is lost with the next restart.
const ACTIVE: &str = "\
/srv/media/library/films\t10.20.0.0/24(ro,sync,root_squash,mountpoint,sec=sys)
/srv/media/library/series\t10.20.0.0/24(ro,sync,root_squash,mountpoint,sec=sys)
/srv/media/exchange\t10.20.0.0/24(rw,sync,root_squash,sec=sys)
";

pub(super) fn samba() -> Samba {
    let mut samba = Samba::new(SAMBA);
    // Kim could sign in once.
    for (name, enabled) in [("alex", true), ("kim", false)] {
        let entry = (enabled, "their secret".into());
        samba.accounts.insert(name.into(), entry);
    }
    samba
}

pub(super) fn exports() -> Exports {
    let new = Exports::new(&[]);
    let client = |host, minor, name: &str| NfsClient {
        address: IpAddr::from([10, 20, 0, host]),
        minor,
        name: name.into(),
    };
    let server = NfsServer {
        clients: [
            client(15, 2, "Linux NFSv4.2 desk"),
            client(16, 0, "Linux NFSv4.0 10.20.0.16/10.20.0.2"),
        ]
        .into(),
        ..new.server.clone()
    };
    let files = Files {
        exports: Ok(vec![
            (EXPORTS.into(), BY_HAND.into()),
            ("/etc/exports.d/zfs.exports".into(), SHARENFS.into()),
        ]),
        active: Ok(ACTIVE.into()),
        own_shares: Ok(String::new()),
        smbd_runs: true,
        avahi_runs: false,
        nfsd_runs: true,
        nfs_conf: new.files.nfs_conf.clone(),
    };
    Exports {
        files,
        server,
        ..new
    }
}
