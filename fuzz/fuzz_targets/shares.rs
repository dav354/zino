//! Every source of shares, separated by NUL: `/etc/exports`, Zino's exports, the server's table,
//! the output of `testparm` and Zino's Samba file.
#![no_main]

use libfuzzer_sys::fuzz_target;
use zino_core::dataset;
use zino_core::query::Query;
use zino_core::share::{
    EXPORTS, Files, OWN_EXPORTS, Origin, Protocol, Servers, State, observe, own_exports,
    write_exports,
};
use zino_fuzz::{Host, block_on};

fuzz_target!(|input: &str| {
    let mut parts = input.split('\0').map(str::to_owned);
    let mut next = || parts.next().unwrap_or_default();
    let exports = vec![(EXPORTS.into(), next()), (OWN_EXPORTS.into(), next())];
    let active = next();
    let samba = next();
    let own = own_exports(&exports);
    if let Some(own) = &own {
        let text = &exports[1].1;
        assert!(text.is_empty() || write_exports(own) == *text);
    }
    let files = Files {
        exports: Ok(exports),
        active: Ok(active),
        own_shares: Ok(next()),
        smbd_runs: true,
        avahi_runs: false,
        nfsd_runs: true,
        ..Files::default()
    };
    let host = Host::answering(|q| *q == Query::Samba, samba.as_bytes()).with_files(files);
    let datasets = dataset::list(host.answer(&Query::DatasetList).capture()).unwrap();
    let installed = Servers {
        smb: true,
        nfs: true,
    };
    let found = block_on(observe(&host, installed, Some(&datasets)));
    assert!(found.errors.is_empty(), "{:?}", found.errors);
    for share in &found.shares {
        if share.protocol == Protocol::Nfs {
            assert!(share.path.starts_with('/') && !share.access.is_empty());
            assert_eq!(share.file.is_none(), share.state == State::Unsaved);
        }
        let managed = share.origin == Origin::Managed && share.protocol == Protocol::Nfs;
        assert!(!managed || own.iter().flatten().any(|export| export.path == share.path));
    }
});
