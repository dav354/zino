//! Key changes run up to two commands; each can fail, and the state can change in between.

use super::*;
use crate::common::helper::{ENCRYPTED, Step, key_query, key_reading, key_request, set_passphrase};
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
