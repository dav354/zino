//! Shares as a Debian guest with Samba, an NFS server and OpenZFS had them.

use crate::common::{ok, share_probe};
use zino_core::dataset;
use zino_core::query::{Query, Run, Runner};
use zino_core::share::{
    EXPORTS, Files, OWN_EXPORTS, Origin, Protocol, Servers, Share, State, nfsd_runs, observe,
};

/// The guest while the servers ran, after changes past them, or with both stopped.
struct Guest(&'static str);

impl Guest {
    fn text(&self, name: &str) -> String {
        let probe = share_probe(&format!("{}-{name}", self.0));
        probe["stdout"].as_str().unwrap().into()
    }
}

impl Runner for Guest {
    async fn run(&self, query: Query) -> Run {
        ok(self
            .text(match query {
                Query::Samba => "samba",
                Query::Sharing => "sharing",
                Query::DatasetList => "datasets",
                other => panic!("{other:?} says nothing about shares"),
            })
            .as_bytes())
    }

    async fn share_files(&self) -> Files {
        let file = |path: &str, name| (path.into(), self.text(name));
        Files {
            exports: Ok(vec![
                file(EXPORTS, "exports"),
                file("/etc/exports.d/zfs.exports", "zfs-exports"),
                file(OWN_EXPORTS, "zino-exports"),
            ]),
            active: Ok(self.text("active")),
            own_shares: Ok(self.text("zino-samba")),
            smbd_runs: share_probe(&format!("{}-smbd", self.0))["exit"] == 0,
            avahi_runs: false,
            nfsd_runs: nfsd_runs(&self.text("nfsd")),
            ..Files::default()
        }
    }
}

async fn shares(phase: &'static str) -> Vec<Share> {
    let guest = Guest(phase);
    let datasets = dataset::list(guest.run(Query::DatasetList).await.capture()).unwrap();
    let servers = Servers {
        smb: true,
        nfs: true,
    };
    let found = observe(&guest, servers, Some(&datasets)).await;
    assert!(found.errors.is_empty(), "{:?}", found.errors);
    found.shares
}

/// Origin, state and filesystem of the shares called `name`.
fn facts<'s>(
    shares: &'s [Share],
    protocol: Protocol,
    name: &str,
) -> Vec<(Origin, State, Option<&'s str>)> {
    let named = shares
        .iter()
        .filter(|s| s.protocol == protocol && s.name == name);
    named
        .map(|s| {
            let dataset = s.dataset.as_ref().map(|(name, _)| name.as_str());
            (s.origin, s.state, dataset)
        })
        .collect()
}

#[tokio::test]
async fn every_source_of_the_guest_is_told_apart() {
    use Origin::{Conflict, Edited, External, Managed, OpenZfs};
    use Protocol::{Nfs, Smb};
    use State::{Active, Inactive, Unknown};
    let shares = shares("running").await;
    let facts = |protocol, name| facts(&shares, protocol, name);
    assert_eq!(
        facts(Nfs, "/srv/media"),
        [(Managed, Active, Some("tank/media"))]
    );
    assert_eq!(
        facts(Nfs, "/srv/with space"),
        [(External, Active, Some("tank/space"))]
    );
    assert_eq!(
        facts(Nfs, "/srv/native"),
        [(OpenZfs, Active, Some("tank/native"))]
    );
    assert_eq!(
        facts(Nfs, "/srv/locked"),
        [(OpenZfs, Active, Some("tank/locked"))]
    );
    // The server uses one of the two entries.
    let both = facts(Nfs, "/srv/both");
    assert!(both.iter().all(|(origin, ..)| *origin == Conflict));
    let mut states: Vec<_> = both.iter().map(|(_, state, _)| *state).collect();
    states.sort_by_key(|state| *state == Inactive);
    assert_eq!(states, [Active, Inactive]);
    // Written by hand there.
    assert_eq!(facts(Smb, "docs"), [(Edited, Active, Some("tank/docs"))]);
    assert_eq!(
        facts(Smb, "byhand"),
        [(External, Active, Some("tank/media"))]
    );
    assert_eq!(
        facts(Smb, "tank_native"),
        [(OpenZfs, Unknown, Some("tank/native"))]
    );
    let docs = shares.iter().find(|s| s.name == "docs").unwrap();
    assert!(docs.guarded);
    let access: Vec<_> = docs
        .access
        .iter()
        .map(|a| (a.who.as_str(), a.write))
        .collect();
    assert_eq!(access, [("alice", true), ("@users", false)]);
}

#[tokio::test]
async fn changes_past_the_server_show_in_the_state() {
    let shares = shares("drifted").await;
    let docs = facts(&shares, Protocol::Nfs, "/srv/docs");
    let docs: Vec<_> = docs.iter().map(|(_, state, _)| *state).collect();
    assert!(docs.contains(&State::Inactive) && docs.contains(&State::Unsaved));
    assert_eq!(docs.len(), 2);
    // OpenZFS shares it again only once it is mounted.
    let locked = facts(&shares, Protocol::Nfs, "/srv/locked");
    let expected = (Origin::OpenZfs, State::Inactive, Some("tank/locked"));
    assert_eq!(locked, [expected]);
}

#[tokio::test]
async fn stopped_servers_offer_nothing() {
    for share in shares("stopped").await {
        let native = share.origin == Origin::OpenZfs && share.protocol == Protocol::Smb;
        let state = if native {
            State::Unknown
        } else {
            State::Inactive
        };
        assert_eq!(share.state, state, "{}", share.name);
    }
}
