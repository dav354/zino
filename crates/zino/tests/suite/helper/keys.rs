//! Key changes run up to two commands; each can fail, and the state can change in between.

use super::*;
use crate::common::helper::{
    ENCRYPTED, Step, key_member, key_query, key_reading, key_request, set_passphrase,
};
use serde_json::Value;

const PASSPHRASE: &str = "fixture-not-a-real-key";

type Edit = fn(&mut Value);

/// The key status of the encryption root and whether it is mounted.
fn state(doc: &mut Value, status: &str, mounted: &str) {
    set_source(doc, ENCRYPTED, "keystatus", status, "NONE", "-");
    set_source(doc, ENCRYPTED, "mounted", mounted, "NONE", "-");
}

fn replace_grant(doc: &mut Value) {
    set_source(doc, "tank/media", "guid", "424242", "NONE", "-");
}

fn reading(doc: &Value) -> Run {
    common::ok(&serde_json::to_vec(doc).unwrap())
}

/// A root whose commands end as `steps` say, and a request to change the key from its first state.
fn prepared(action: &str, before: (&str, &str), steps: &[(bool, Edit)]) -> (Fake, Vec<u8>) {
    let root = Fake::inventory(&["idle"]);
    let mut doc = key_reading(&root, "prompt", "on");
    state(&mut doc, before.0, before.1);
    root.set(key_query(), reading(&doc));
    let mut request = key_request(&doc, action);
    if action != "unload" {
        set_passphrase(&mut request, PASSPHRASE);
    }
    for (ok, edit) in steps {
        edit(&mut doc);
        root.steps.lock().unwrap().push_back(Step {
            ok: *ok,
            readings: vec![(key_query(), reading(&doc))],
            meanwhile: None,
        });
    }
    (root, serde_json::to_vec(&request).unwrap())
}

/// The `zfs` subcommands that ran, all of them on the encryption root.
fn ran(root: &Fake) -> Vec<String> {
    let commands = root.commands();
    assert!(commands.iter().all(|c| c.last().unwrap() == ENCRYPTED));
    commands.into_iter().map(|mut c| c.remove(0)).collect()
}

const LOCKED: (&str, &str) = ("unavailable", "no");
const MOUNTED: (&str, &str) = ("available", "yes");

const fn unchanged(_: &mut Value) {}
fn locked(doc: &mut Value) {
    state(doc, "unavailable", "no");
}
fn loaded(doc: &mut Value) {
    state(doc, "available", "no");
}
fn mounted(doc: &mut Value) {
    state(doc, "available", "yes");
}

#[tokio::test]
async fn every_key_change_confirms_each_step_before_the_next() {
    struct Case {
        name: &'static str,
        action: &'static str,
        before: (&'static str, &'static str),
        steps: &'static [(bool, Edit)],
        reason: Option<Reason>,
        ran: &'static [&'static str],
    }
    let load = Case {
        name: "a loaded key mounts the filesystem",
        action: "load",
        before: LOCKED,
        steps: &[(true, loaded), (true, mounted)],
        reason: None,
        ran: &["load-key", "mount"],
    };
    let unload = Case {
        name: "a mounted filesystem is unmounted and locked",
        action: "unload",
        before: MOUNTED,
        steps: &[(true, loaded), (true, locked)],
        reason: None,
        ran: &["unmount", "unload-key"],
    };
    let change = Case {
        name: "a mounted filesystem stays mounted under its new passphrase",
        action: "change",
        before: MOUNTED,
        steps: &[(true, unchanged)],
        reason: None,
        ran: &["change-key"],
    };
    let cases = [
        Case {
            name: "a wrong passphrase leaves the key locked",
            steps: &[(false, unchanged)],
            reason: Some(Reason::KeyUnchanged),
            ran: &["load-key"],
            ..load
        },
        Case {
            name: "loading reports failure but the key is available",
            steps: &[(false, loaded)],
            reason: Some(Reason::CommandFailed),
            ran: &["load-key"],
            ..load
        },
        Case {
            name: "loading reports success but the key stays locked",
            steps: &[(true, unchanged)],
            reason: Some(Reason::Unverified),
            ran: &["load-key"],
            ..load
        },
        Case {
            name: "the key is loaded but mounting fails",
            steps: &[(true, loaded), (false, unchanged)],
            reason: Some(Reason::KeyPartlyApplied),
            ..load
        },
        Case {
            name: "mounting reports success but nothing is mounted",
            steps: &[(true, loaded), (true, unchanged)],
            reason: Some(Reason::Unverified),
            ..load
        },
        Case {
            name: "a busy filesystem is neither unmounted nor locked",
            steps: &[(false, unchanged)],
            reason: Some(Reason::KeyUnchanged),
            ran: &["unmount"],
            ..unload
        },
        Case {
            name: "unmounting reports failure but it is unmounted",
            steps: &[(false, loaded)],
            reason: Some(Reason::CommandFailed),
            ran: &["unmount"],
            ..unload
        },
        Case {
            name: "unmounting reports success but it is still mounted",
            steps: &[(true, unchanged)],
            reason: Some(Reason::KeyPartlyApplied),
            ran: &["unmount"],
            ..unload
        },
        Case {
            name: "the grant was replaced while unmounting",
            steps: &[(true, |doc| {
                loaded(doc);
                replace_grant(doc);
            })],
            reason: Some(Reason::KeyPartlyApplied),
            ran: &["unmount"],
            ..unload
        },
        Case {
            name: "unmounted, but the key could not be unloaded",
            steps: &[(true, loaded), (false, unchanged)],
            reason: Some(Reason::KeyPartlyApplied),
            ..unload
        },
        Case {
            name: "unloading reports success but the key is still available",
            steps: &[(true, loaded), (true, unchanged)],
            reason: Some(Reason::Unverified),
            ..unload
        },
        Case {
            // The reading cannot tell the old passphrase from the new one.
            name: "a failed change never claims that nothing changed",
            steps: &[(false, unchanged)],
            reason: Some(Reason::CommandFailed),
            ..change
        },
        load,
        unload,
        change,
    ];
    for case in cases {
        let (root, body) = prepared(case.action, case.before, case.steps);
        let response = helper::handle(&root, false, &granted(Some(&media())), &body).await;
        assert_eq!(response.reason, case.reason, "{}", case.name);
        assert_eq!(ran(&root), case.ran, "{}", case.name);
    }
}

#[tokio::test]
async fn an_unlocked_filesystem_is_shared_again() {
    for (ok, reason) in [(true, None), (false, Some(Reason::NotShared))] {
        let steps: &[(bool, Edit)] = &[(true, loaded), (true, mounted), (ok, unchanged)];
        let share = |doc: &mut Value| set_source(doc, ENCRYPTED, "sharenfs", "on", "LOCAL", "-");
        let (root, body) = prepared("load", LOCKED, steps);
        root.edit(key_query(), share);
        for step in root.steps.lock().unwrap().iter_mut() {
            let Run::Success { stdout, .. } = &mut step.readings[0].1 else {
                unreachable!()
            };
            let mut doc = serde_json::from_slice(stdout).unwrap();
            share(&mut doc);
            *stdout = serde_json::to_vec(&doc).unwrap();
        }
        let mut request: Value = serde_json::from_slice(&body).unwrap();
        request["op"]["key"]["plan"]["before"]["mount"]["shared"] = json!(true);
        let body = serde_json::to_vec(&request).unwrap();
        let response = helper::handle(&root, false, &granted(Some(&media())), &body).await;
        assert_eq!(response.reason, reason);
        let left = Payload::Refused(vec![ENCRYPTED.into()]);
        let payload = reason.map_or(Payload::None, |_| left);
        assert_eq!(response.payload, payload);
        assert_eq!(ran(&root), ["load-key", "mount", "share"]);
    }
}

#[tokio::test]
async fn only_the_key_command_receives_the_passphrase() {
    let (root, body) = prepared("load", LOCKED, &[(true, loaded), (true, mounted)]);
    let response = helper::handle(&root, false, &granted(Some(&media())), &body).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(
        *root.secrets.lock().unwrap(),
        [
            Some(serde_json::from_value(json!(PASSPHRASE)).unwrap()),
            None
        ]
    );
    assert!(!format!("{:?}", root.commands()).contains(PASSPHRASE));
}

#[tokio::test]
async fn a_failed_key_command_says_nothing_but_the_others_do() {
    let cases: [(_, _, &[(bool, Edit)], _); 5] = [
        ("load", LOCKED, &[(false, unchanged)], None),
        ("change", MOUNTED, &[(false, unchanged)], None),
        (
            "load",
            LOCKED,
            &[(true, loaded), (false, unchanged)],
            Some("why"),
        ),
        ("unload", MOUNTED, &[(false, unchanged)], Some("why")),
        (
            "unload",
            MOUNTED,
            &[(true, loaded), (false, unchanged)],
            Some("why"),
        ),
    ];
    for (action, before, steps, text) in cases {
        let (root, body) = prepared(action, before, steps);
        let root = root.saying("why");
        let response = helper::handle(&root, false, &granted(Some(&media())), &body).await;
        assert!(!response.ok(), "{action}");
        let said = response.native.map(|native| native.text());
        assert_eq!(said.as_deref(), text, "{action} {}", steps.len());
    }
}

#[tokio::test]
async fn a_client_that_leaves_stops_the_next_key_step() {
    type Case = (
        &'static str,
        (&'static str, &'static str),
        &'static [(bool, Edit)],
        &'static str,
        &'static [&'static str],
    );
    let cases: [Case; 3] = [
        ("load", LOCKED, &[], "not_allowed", &[]),
        (
            "load",
            LOCKED,
            &[(true, loaded), (true, mounted)],
            "key_partly_applied",
            &["load-key"],
        ),
        (
            "unload",
            MOUNTED,
            &[(true, loaded), (true, locked)],
            "key_partly_applied",
            &["unmount"],
        ),
    ];
    for (action, before, steps, result, commands) in cases {
        let (root, mut body) = prepared(action, before, steps);
        body.push(b'\n');
        let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut client, &body)
            .await
            .unwrap();
        // Leave while the first command runs, or before it if there is none.
        match root.steps.lock().unwrap().front_mut() {
            Some(first) => first.meanwhile = Some(Box::new(move || drop(client))),
            None => drop(client),
        }
        let scratch = Scratch::new();
        let listen = Listen {
            grants: Grants::dataset(media()),
            ..scratch.listen(own_uid())
        };
        let log = helper::answer(&root, &listen, server).await.unwrap();
        let expected = format!("op=dataset.{action}-key dataset={ENCRYPTED} result={result}");
        assert!(log.contains(&expected), "{log}");
        assert_eq!(ran(&root), commands, "{log}");
    }
}

const INNER: &str = "tank/media/photos/2026";
const DEEP: &str = "tank/media/photos/2026/raw";
const CLONE: &str = "tank/media/clone";

/// A locked root with filesystems that use its key, one of them mounted inside the clone although
/// its name sorts first, and three that stay unmounted.
fn family() -> (Fake, Value) {
    let root = Fake::inventory(&["idle"]);
    let mut doc = key_reading(&root, "prompt", "on");
    for (name, guid, place) in [
        (CLONE, "9001", ["/srv/a", "on", "off"]),
        (INNER, "9002", ["/srv/a/2026", "on", "on"]),
        (DEEP, "9003", ["/srv/a/2026/raw", "on", "off"]),
        ("tank/media/photos/off", "9004", ["/srv/off", "off", "off"]),
        ("tank/media/photos/etc", "9005", ["/etc/x", "on", "off"]),
        ("tank/media/photos/none", "9006", ["none", "on", "off"]),
    ] {
        key_member(&mut doc, name, guid, place);
    }
    root.set(key_query(), reading(&doc));
    (root, doc)
}

/// The key of everything is there.
fn unlock(doc: &mut Value) {
    let datasets = doc["datasets"].as_object_mut().unwrap();
    for record in datasets.values_mut() {
        let props = &mut record["properties"];
        if props["encryptionroot"]["value"] == ENCRYPTED {
            props["keystatus"]["value"] = json!("available");
        }
    }
}

fn mount(doc: &mut Value, name: &str) {
    set_source(doc, name, "mounted", "yes", "NONE", "-");
}

/// Whether a command succeeds, and what the host looks like after it.
type After<'a> = (bool, &'a dyn Fn(&mut Value));

/// Load the key over the socket, while the reading changes with each command as `edits` say.
async fn load(edits: &[After<'_>]) -> (Response, Vec<Vec<String>>) {
    let (root, mut doc) = family();
    let mut request = key_request(&doc, "load");
    set_passphrase(&mut request, PASSPHRASE);
    for (ok, edit) in edits {
        edit(&mut doc);
        root.steps.lock().unwrap().push_back(Step {
            ok: *ok,
            readings: vec![(key_query(), reading(&doc))],
            meanwhile: None,
        });
    }
    let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
    let line = format!("{request}\n");
    tokio::io::AsyncWriteExt::write_all(&mut client, line.as_bytes())
        .await
        .unwrap();
    let scratch = Scratch::new();
    let listen = Listen {
        grants: Grants::dataset(media()),
        ..scratch.listen(own_uid())
    };
    helper::answer(&root, &listen, server).await.unwrap();
    let mut answer = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut client, &mut answer)
        .await
        .unwrap();
    (serde_json::from_slice(&answer).unwrap(), root.commands())
}

#[tokio::test]
async fn a_loaded_key_mounts_everything_that_it_unlocks() {
    let steps: [After<'_>; 6] = [
        (true, &unlock),
        (true, &|doc| mount(doc, ENCRYPTED)),
        (true, &|doc| mount(doc, CLONE)),
        (true, &|doc| mount(doc, INNER)),
        (true, &|doc| mount(doc, DEEP)),
        (true, &|_| {}),
    ];
    let (response, ran) = load(&steps).await;
    assert_eq!(response.reason, None);
    let expected = [
        ["load-key", "--", ENCRYPTED],
        ["mount", "--", ENCRYPTED],
        ["mount", "--", CLONE],
        ["mount", "--", INNER],
        ["mount", "--", DEEP],
        ["share", "--", INNER],
    ];
    assert_eq!(ran, expected);
}

#[tokio::test]
async fn a_mount_that_fails_ends_it_and_names_what_is_left() {
    type Edit = fn(&mut Value);
    let left = [CLONE, INNER, DEEP];
    let replaced: Edit = |doc| {
        mount(doc, ENCRYPTED);
        set_source(doc, CLONE, "guid", "77", "NONE", "-");
    };
    let moved: Edit = |doc| {
        mount(doc, ENCRYPTED);
        set_source(doc, CLONE, "mountpoint", "/srv/b", "LOCAL", "-");
    };
    let rekeyed: Edit = |doc| {
        mount(doc, ENCRYPTED);
        set_source(doc, CLONE, "encryptionroot", CLONE, "NONE", "-");
    };
    let regranted: Edit = |doc| {
        mount(doc, ENCRYPTED);
        replace_grant(doc);
    };
    let both = ["load-key", "mount"];
    for (case, second, third, reason, ran) in [
        (
            "another filesystem",
            replaced,
            None,
            Reason::KeyPartlyApplied,
            &both[..],
        ),
        (
            "another place",
            moved,
            None,
            Reason::KeyPartlyApplied,
            &both,
        ),
        (
            "another key",
            rekeyed,
            None,
            Reason::KeyPartlyApplied,
            &both,
        ),
        (
            "another grant",
            regranted,
            None,
            Reason::KeyPartlyApplied,
            &both,
        ),
        (
            "a failure",
            (|doc| mount(doc, ENCRYPTED)) as Edit,
            Some((false, unchanged as Edit)),
            Reason::KeyPartlyApplied,
            &["load-key", "mount", "mount"],
        ),
        (
            "a mount that nobody sees",
            |doc| mount(doc, ENCRYPTED),
            Some((true, unchanged as Edit)),
            Reason::Unverified,
            &["load-key", "mount", "mount"],
        ),
    ] {
        let mut steps: Vec<After<'_>> = vec![(true, &unlock), (true, &second)];
        if let Some((ok, edit)) = &third {
            steps.push((*ok, edit));
        }
        let (response, commands) = load(&steps).await;
        assert_eq!(response.reason, Some(reason), "{case}");
        let names = left.map(str::to_owned).to_vec();
        assert_eq!(response.payload, Payload::Refused(names), "{case}");
        let commands: Vec<_> = commands.iter().map(|command| command[0].as_str()).collect();
        assert_eq!(commands, ran, "{case}");
    }
}

#[test]
fn what_a_load_leaves_is_believed_only_for_the_reviewed_mounts() {
    let (_, doc) = family();
    let request: DatasetRequest = serde_json::from_value(key_request(&doc, "load")).unwrap();
    let evidence = |reason, name: &str| {
        let left = Payload::Refused(vec![name.into()]);
        helper::Operation::evidence(
            &request,
            Response {
                read_only: false,
                reason,
                payload: left,
                native: None,
            },
        )
    };
    let failed = Some(Reason::KeyPartlyApplied);
    assert!(evidence(failed, INNER).is_some());
    assert!(evidence(failed, "tank/media/photos/off").is_none());
    assert!(evidence(None, INNER).is_none());
}
