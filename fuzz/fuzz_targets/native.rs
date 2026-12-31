//! Output of native commands: one line with the command, such as `zfs list`, then what it printed.
#![no_main]

use std::collections::BTreeSet;

use libfuzzer_sys::{Corpus, fuzz_target};
use serde_json::to_vec;
use zino_core::change::{DestructiveAction, in_subtree};
use zino_core::dataset::{self, Compare, compare};
use zino_core::format::misleading;
use zino_core::parameter::change::{self, Changes, OWN, ParameterPlan};
use zino_core::parameter::{ModuleFiles, Value, module};
use zino_core::query::Query;
use zino_core::share::{
    Configured, MAX_CLIENTS, NFS_CONF, NfsClient, NfsServer, NfsSettings, OWN_NFS_CONF,
    own_settings,
};
use zino_core::zpool::parse_pools;
use zino_core::{accounts::Names, discovery, maintenance, smart, task};
use zino_fuzz::{GRANT, Host, block_on, grant, success};
use zino_helper::{
    DatasetOp, DatasetRequest, DiskRequest, Operation, Payload, Response, ShareOp, ShareRequest,
};

fuzz_target!(|input: &[u8]| -> Corpus {
    let Some(end) = input.iter().position(|b| *b == b'\n') else {
        return Corpus::Reject;
    };
    let output = &input[end + 1..];
    match &input[..end] {
        b"zpool list" => pool_list(output),
        b"zpool get" => pool_features(output),
        b"zpool status" => pool_status(output),
        b"zfs version" => versions(output),
        b"zfs list" => dataset_list(output),
        b"zfs get" => dataset_get(output),
        b"zfs diff" => diff(output),
        b"zfs destroy" => plan(|q| matches!(q, Query::DestroyPreview { .. }), output),
        b"journalctl" => journal(output),
        b"systemctl" => drop(task::units(success(output))),
        b"getent" => names(output),
        b"smartctl" => disk(output),
        b"nfsd" => nfs_server(output),
        b"nfs.conf" => nfs_conf(output),
        b"modinfo" => parameters("", output, b""),
        b"modprobe" => parameters("", b"", output),
        b"modprobe.d" => modprobe_d(output),
        _ => return Corpus::Reject,
    }
    Corpus::Keep
});

/// Plan every kind of destroy and rollback on a host where `output` answers one query.
fn plan(which: fn(&Query) -> bool, output: &[u8]) {
    let host = Host::answering(which, output);
    for action in [
        DestructiveAction::Dataset("tank/media/private".into()),
        DestructiveAction::Selection("tank/media@a,b".into()),
        DestructiveAction::Rollback("tank/media@a".into()),
        DestructiveAction::Snapshots {
            name: "tank/media@a".into(),
            recursive: true,
        },
    ] {
        let read = |query| std::future::ready(host.answer(&query));
        if let Ok(plan) = block_on(action.inspect(read, "tank")) {
            assert!(plan.well_formed());
            let dataset = action.dataset().unwrap();
            for snapshot in plan.snapshots.iter().chain(&plan.rollback_to) {
                assert!(in_subtree(
                    snapshot.name.split('@').next().unwrap(),
                    dataset
                ));
            }
        }
    }
}

fn pool_list(output: &[u8]) {
    if let Ok(pools) = parse_pools(success(output), None) {
        let guids: BTreeSet<_> = pools.iter().map(|pool| pool.guid).collect();
        assert_eq!(guids.len(), pools.len());
        assert!(!output.is_empty(), "a blank listing needs a status");
    }
}

fn pool_features(output: &[u8]) {
    if let Ok(pools) = discovery::pool_features(success(output), None) {
        to_vec(&pools).unwrap();
    }
}

fn pool_status(output: &[u8]) {
    let topology = discovery::pool_status(success(output), None);
    let tasks = task::pools(success(output));
    // Both read the same document, so they agree on whether it is one and on its pools.
    assert_eq!(topology.as_ref().err(), tasks.as_ref().err());
    if parse_pools(success(b""), Some(success(output))).is_ok() {
        assert!(tasks.as_ref().is_ok_and(|pools| pools.is_empty()));
    }
    let (Ok(topology), Ok(tasks)) = (topology, tasks) else {
        return;
    };
    to_vec(&topology).unwrap();
    assert_eq!(topology.pools.len() + topology.errors.len(), tasks.len());
    for (name, pool) in tasks {
        let observed = maintenance::observe(success(output), &name);
        assert_eq!(observed.is_ok(), pool.is_ok());
        if let Ok(pool) = pool {
            to_vec(&pool.tasks).unwrap();
            assert_eq!(observed.unwrap().unwrap().guid, pool.guid.to_string());
            if let Some(root) = topology.pools.get(&name) {
                assert_eq!(root.guid, pool.guid);
            }
        }
    }
}

fn versions(output: &[u8]) {
    let versions = discovery::versions(success(output));
    for version in [&versions.userland, &versions.module].into_iter().flatten() {
        assert!(version.starts_with("zfs-") && version.is_ascii());
    }
}

fn dataset_list(output: &[u8]) {
    if let Ok(listed) = dataset::list(success(output)) {
        to_vec(&listed).unwrap();
        let guids: BTreeSet<_> = listed.values().map(|dataset| dataset.guid).collect();
        assert_eq!(guids.len(), listed.len());
        assert!(listed.keys().all(|name| !name.contains('@')));
    }
    for recursive in [false, true] {
        if let Ok(found) = dataset::snapshots(success(output), GRANT, recursive) {
            for name in found.keys() {
                let parent = dataset::SnapshotName::parse(name).unwrap().dataset();
                assert!(parent.as_str() == GRANT || recursive && parent.within(GRANT));
            }
        }
    }
    let _ = dataset::snapshot_guids(success(output), GRANT);
    plan(|q| matches!(q, Query::SnapshotState { .. }), output);
    plan(|q| matches!(q, Query::Bookmarks(_)), output);
}

fn dataset_get(output: &[u8]) {
    if let Ok(properties) = dataset::properties(success(output), None) {
        to_vec(&properties).unwrap();
    }
    if let Ok(mut settable) = dataset::settable(success(output)) {
        let _ = dataset::add_default_quotas(&mut settable, success(output));
    }
    if let Ok(keys) = dataset::keys(success(output), "tank") {
        assert!(keys.keys().all(|name| in_subtree(name, "tank")));
    }
    let _ = dataset::sharing(success(output));
    let _ = dataset::all_properties(success(output), GRANT);
    let _ = dataset::volume_block_size(success(output), GRANT, 11);
    plan(|q| matches!(q, Query::Origin(_)), output);
    let host = Host::answering(|q| matches!(q, Query::Dependencies(_)), output);
    let listed = dataset::list(host.answer(&Query::DatasetList).capture());
    let _ = block_on(dataset::observe_dependencies(&host, &listed, GRANT));
}

/// What the helper may answer to `request` fits the reply limit, and `serve` believes it.
fn deliverable(request: &impl Operation, payload: Payload) {
    let response = Response {
        read_only: false,
        reason: None,
        payload,
        native: None,
    };
    assert!((to_vec(&response).unwrap().len() as u64) < request.reply_limit());
    assert!(request.evidence(response).is_some());
}

fn diff(output: &[u8]) {
    if let Ok(found) = compare::parse(success(output), "/mnt/media") {
        let shown = found.entries.iter().map(|entry| entry.label());
        assert!(!shown.into_iter().any(|label| label.chars().any(misleading)));
        let input = Compare {
            from: "tank/media@a".into(),
            to: None,
        };
        let request = DatasetRequest::new(grant(), DatasetOp::Compare(input));
        deliverable(&request, Payload::Comparison(found));
    }
}

fn disk(output: &[u8]) {
    if let Some(smart) = smart::parse(output) {
        deliverable(&DiskRequest::new("tank", 2), Payload::Smart(smart));
    }
}

/// `threads`, `versions` and then `info` of each client, separated by NUL.
fn nfs_server(output: &[u8]) {
    let Ok(text) = std::str::from_utf8(output) else {
        return;
    };
    let mut parts = text.split('\0');
    let threads = parts.next().unwrap_or_default();
    let settings = NfsSettings::running(parts.next().unwrap_or_default(), threads);
    let clients = parts.filter_map(NfsClient::parse).take(MAX_CLIENTS);
    if let Some(settings) = settings {
        let server = NfsServer {
            settings,
            clients: clients.collect(),
            more: false,
        };
        deliverable(
            &ShareRequest::new(ShareOp::NfsServer),
            Payload::NfsServer(server),
        );
    }
}

/// `/etc/nfs.conf`, Zino's file and one after it, separated by NUL.
fn nfs_conf(output: &[u8]) {
    let Ok(text) = std::str::from_utf8(output) else {
        return;
    };
    let paths = [NFS_CONF, OWN_NFS_CONF, "/etc/nfs.conf.d/zz.conf"];
    let files = paths.into_iter().zip(text.splitn(3, '\0'));
    let files: Vec<_> = files.map(|(p, t)| (p.to_owned(), t.to_owned())).collect();
    let configured = Configured::read(&files);
    if let Some(Some(own)) = own_settings(&files) {
        assert_eq!(own.write(), files[1].1);
        assert!(files.len() == 3 || configured.file("threads") == Some(OWN_NFS_CONF));
    }
}

/// Another file, Zino's, one after it, the kernel command line and `modprobe`, separated by NUL.
fn modprobe_d(output: &[u8]) {
    if let Ok(text) = std::str::from_utf8(output) {
        let (files, options) = text.rsplit_once('\0').unwrap_or((text, ""));
        parameters(files, b"", options.as_bytes());
    }
}

/// Zino's file never holds more than one line for each parameter it changed, whatever is around it.
fn parameters(files: &str, meanings: &[u8], options: &[u8]) {
    let mut parts = files.split('\0').map(str::to_owned);
    let paths = ["/etc/modprobe.d/zfs.conf", OWN, "/etc/modprobe.d/zz.conf"];
    let configuration = paths.map(|path| (path.to_owned(), parts.next().unwrap_or_default()));
    let own = configuration[1].1.clone();
    if own.is_empty() || change::read(&own).is_some() {
        let lines = change::read(&own).unwrap_or_default();
        assert_eq!(change::write(&lines).unwrap_or_default(), own);
    }
    let value = |(name, text): (&str, &str)| Value {
        name: name.into(),
        text: Some(text.into()),
        changeable: true,
    };
    let values = [("zfs_txg_timeout", "5"), ("zio_taskq_read", "a b")];
    let files = ModuleFiles {
        values: Ok(values.map(value).into()),
        configuration: Ok(configuration.into()),
        command_line: Ok(parts.next().unwrap_or_default()),
        arc: Ok("c_min 4 1\nc_max 4 2\n".into()),
        mounts: Ok("a / ext4 rw 0 0\n".into()),
    };
    let run = |stdout: &[u8]| zino_core::query::Run::Success {
        stdout: stdout.into(),
        stderr: Vec::new(),
    };
    let module = module(files, &run(meanings), &run(options));
    let wanted = [("zfs_txg_timeout", "7"), ("zio_taskq_read", "c d")];
    let wanted = wanted.map(|(name, value)| (name.to_owned(), Some(value.to_owned())));
    if let Ok(plan) = ParameterPlan::inspect(&module, &Changes::from(wanted)) {
        assert!(plan.after.len() <= plan.before.len() + 2);
        let text = change::write(&plan.after).unwrap();
        assert_eq!(change::read(&text), Some(plan.after));
    }
}

fn journal(output: &[u8]) {
    if let Ok(entries) = task::history(success(output), success(output)) {
        to_vec(&entries).unwrap();
        assert!(entries.is_sorted_by_key(|entry| entry.time));
        let mut texts = entries
            .iter()
            .flat_map(|entry| [&entry.unit, &entry.pool])
            .flatten();
        assert!(!texts.any(|text| text.contains(char::is_control)));
    }
}

fn names(output: &[u8]) {
    if let Ok(names) = Names::parse(success(output)) {
        let people = names.people();
        assert!(people.is_sorted_by(|a, b| a < b));
        assert!(people.iter().all(|id| names.name(*id).is_some()));
    }
}
