//! What the NAS shares: a few of each origin, and one with a mistake.

use super::Exports;
use zino_core::share::{EXPORTS, Files};

/// Set up by hand. `private` is locked, so its unguarded share shows an empty directory.
pub(super) const SAMBA: &str = "\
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

pub(super) fn exports() -> Exports {
    let files = Files {
        exports: Ok(vec![
            (EXPORTS.into(), BY_HAND.into()),
            ("/etc/exports.d/zfs.exports".into(), SHARENFS.into()),
        ]),
        active: Ok(ACTIVE.into()),
        own_shares: Ok(String::new()),
        smbd_runs: true,
        nfsd_runs: true,
    };
    Exports {
        files,
        ..Exports::new(&[])
    }
}
