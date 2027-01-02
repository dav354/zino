//! Tasks, units and history decoded from the Debian guest's task capture.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use zino_core::task::{self, Kind, Operation, Origin, Outcome, State, Task};
use zino_core::zpool::{Capture, ReadError};

fn report() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/debian-13/openzfs-2.3.9/tasks.json"
    ))
    .unwrap()
}

fn stage(name: &str) -> String {
    let report = report();
    let stage = report["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == name)
        .unwrap_or_else(|| panic!("stage {name}"))
        .clone();
    stage["probes"][0]["stdout"].as_str().unwrap().to_owned()
}

fn ok(stdout: &str) -> Capture<'_> {
    Capture::Success {
        stdout: stdout.as_bytes(),
        stderr: b"",
    }
}

fn tasks(name: &str) -> Vec<Task> {
    task::parse(ok(&stage(name))).unwrap().tasks
}

/// The only pool is unreadable and contributes no task.
fn tank_error(text: &str) -> ReadError {
    let reading = task::parse(ok(text)).unwrap();
    assert_eq!(reading.tasks, []);
    assert_eq!(reading.errors.len(), 1);
    reading.errors["tank"]
}

fn only(name: &str, kind: Kind) -> Task {
    let found: Vec<_> = tasks(name).into_iter().filter(|t| t.kind == kind).collect();
    assert_eq!(found.len(), 1, "{name}: {found:?}");
    found.into_iter().next().unwrap()
}

#[test]
fn an_idle_pool_has_no_tasks() {
    assert_eq!(tasks("idle"), []);
}

#[test]
fn scrub_states_follow_native_status() {
    let running = only("scrub-running", Kind::Scrub);
    assert_eq!(running.state, State::Running);
    assert_eq!(running.pool, "tank");
    assert!(running.done_bytes > 0 && running.done_bytes < running.total_bytes);
    assert_eq!((running.paused_at, running.ended_at), (None, None));
    assert_eq!(running.actor, None);

    // Pausing keeps SCANNING; only scrub_pause tells.
    let paused = only("scrub-paused", Kind::Scrub);
    assert_eq!(paused.state, State::Paused);
    assert!(paused.paused_at.is_some());
    assert_eq!(paused.id, running.id);

    let cancelled = only("scrub-cancelled", Kind::Scrub);
    assert_eq!(cancelled.state, State::Cancelled);
    assert_eq!(cancelled.id, running.id);
    assert!(cancelled.ended_at.is_some() && cancelled.paused_at.is_none());
}

#[test]
fn a_unit_restart_resumes_the_same_scrub() {
    let ids: BTreeSet<_> = [
        "timer-scrub-running",
        "timer-scrub-stopped",
        "timer-scrub-finished",
    ]
    .map(|s| only(s, Kind::Scrub).id)
    .into();
    assert_eq!(ids.len(), 1);
    assert_ne!(
        ids.first(),
        Some(&only("scrub-running", Kind::Scrub).id),
        "a new scrub after a cancel has its own identity"
    );
    assert_eq!(
        only("timer-scrub-stopped", Kind::Scrub).state,
        State::Paused
    );
    let done = only("timer-scrub-finished", Kind::Scrub);
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.errors, Some(0));
}

#[test]
fn trim_is_one_task_per_pool() {
    let running = only("trim-running", Kind::Trim);
    assert_eq!(running.state, State::Running);
    assert_eq!(running.started_at, None, "TRIM has no stable start time");
    assert!(running.total_bytes > running.done_bytes);
    assert_eq!(only("trim-suspended", Kind::Trim).state, State::Paused);
    let done = only("trim-finished", Kind::Trim);
    assert_eq!(done.state, State::Completed);
    assert!(done.ended_at.is_some());
    // The completed scrub and the TRIM stay separate tasks.
    assert_eq!(tasks("trim-finished").len(), 2);
}

#[test]
fn resilver_replaces_the_scrub_and_ignores_the_untrimmed_device() {
    let running = only("resilver-running", Kind::Resilver);
    assert_eq!(running.state, State::Running);
    assert!(
        tasks("resilver-running")
            .iter()
            .all(|t| t.kind != Kind::Scrub)
    );
    let done = only("resilver-finished", Kind::Resilver);
    assert_eq!((done.id, done.state), (running.id, State::Completed));
    // vdd is UNTRIMMED and must not reopen the pool's TRIM.
    assert_eq!(
        only("resilver-finished", Kind::Trim).state,
        State::Completed
    );
}

#[test]
fn malformed_or_inconsistent_status_is_an_error() {
    let mut doc: Value = serde_json::from_str(&stage("scrub-running")).unwrap();
    type Edit = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(Edit, ReadError)> = vec![
        (
            Box::new(|d| d["pools"]["tank"]["scan_stats"]["issued"] = json!("1.2G")),
            ReadError::InvalidOutput,
        ),
        (
            Box::new(|d| d["pools"]["tank"]["scan_stats"]["start_time"] = json!("0")),
            ReadError::InvalidOutput,
        ),
        (
            Box::new(|d| d["pools"]["tank"]["name"] = json!("other")),
            ReadError::InconsistentIdentity,
        ),
        (
            Box::new(|d| {
                d["pools"]["tank"]["scan_stats"]
                    .as_object_mut()
                    .unwrap()
                    .remove("to_examine");
            }),
            ReadError::InvalidOutput,
        ),
    ];
    for (edit, expected) in cases {
        let original = doc.clone();
        edit(&mut doc);
        let text = doc.to_string();
        assert_eq!(tank_error(&text), expected);
        doc = original;
    }
    doc["output_version"]["vers_major"] = json!(1);
    assert_eq!(
        task::parse(ok(&doc.to_string())),
        Err(ReadError::UnsupportedVersion)
    );
    let denied = Capture::Error(ReadError::Denied);
    assert_eq!(task::parse(denied), Err(ReadError::Denied));
    let noisy = Capture::Success {
        stdout: b"{}",
        stderr: b"warning",
    };
    assert_eq!(task::parse(noisy), Err(ReadError::InvalidOutput));
}

#[test]
fn invalid_timestamps_and_conflicting_vdev_identities_are_rejected() {
    let mut doc: Value = serde_json::from_str(&stage("scrub-running")).unwrap();
    doc["pools"]["tank"]["scan_stats"]["start_time"] = json!(u64::MAX.to_string());
    assert_eq!(tank_error(&doc.to_string()), ReadError::InvalidOutput);
    let mut doc: Value = serde_json::from_str(&stage("trim-running")).unwrap();
    let leaves = &mut doc["pools"]["tank"]["vdevs"]["tank"]["vdevs"]["mirror-0"]["vdevs"];
    leaves["vdb"]["guid"] = leaves["vdc"]["guid"].clone();
    assert_eq!(
        tank_error(&doc.to_string()),
        ReadError::InconsistentIdentity
    );
}

#[test]
fn trim_uses_exact_leaf_totals_and_never_guesses_missing_bytes() {
    let mut doc: Value = serde_json::from_str(&stage("trim-running")).unwrap();
    let trim = only("trim-running", Kind::Trim);
    let leaves = &doc["pools"]["tank"]["vdevs"]["tank"]["vdevs"]["mirror-0"]["vdevs"];
    let sum = |field: &str| {
        ["vdb", "vdc"]
            .iter()
            .map(|name| {
                leaves[name][field]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
            })
            .sum::<u64>()
    };
    assert_eq!(trim.done_bytes, sum("trimmed"));
    assert_eq!(trim.total_bytes, sum("to_trim"));
    for value in [Value::Null, json!(u64::MAX.to_string())] {
        doc["pools"]["tank"]["vdevs"]["tank"]["vdevs"]["mirror-0"]["vdevs"]["vdb"]["trimmed"] =
            value;
        assert_eq!(tank_error(&doc.to_string()), ReadError::InvalidOutput);
    }
}

#[test]
fn unfamiliar_states_and_functions_are_not_guessed() {
    let mut doc: Value = serde_json::from_str(&stage("scrub-running")).unwrap();
    doc["pools"]["tank"]["scan_stats"]["state"] = json!("SOMETHING_NEW");
    let text = doc.to_string();
    assert_eq!(
        task::parse(ok(&text)).unwrap().tasks[0].state,
        State::Unknown
    );
    doc["pools"]["tank"]["scan_stats"]["function"] = json!("ERRORSCRUB");
    let text = doc.to_string();
    assert_eq!(task::parse(ok(&text)).unwrap().tasks, []);
}

#[test]
fn origin_comes_only_from_an_active_matching_unit() {
    let mut scrub = only("timer-scrub-running", Kind::Scrub);
    let active: Result<BTreeSet<String>, ReadError> =
        Ok(["zfs-scrub@tank.service".to_string()].into());
    task::attribute(&mut scrub, &active, None);
    assert_eq!(scrub.origin, Origin::Unit("zfs-scrub@tank.service".into()));

    let other: Result<BTreeSet<String>, ReadError> =
        Ok(["zfs-scrub@other.service".to_string()].into());
    task::attribute(&mut scrub, &other, None);
    assert_eq!(scrub.origin, Origin::External);

    let unreadable = Err(ReadError::CommandFailed);
    task::attribute(&mut scrub, &unreadable, None);
    assert_eq!(scrub.origin, Origin::Unknown);

    // Once the unit has finished, earlier evidence stays.
    let mut done = only("timer-scrub-finished", Kind::Scrub);
    let earlier = Origin::Unit("zfs-scrub@tank.service".into());
    task::attribute(&mut done, &Ok(BTreeSet::new()), Some(&earlier));
    assert_eq!(done.origin, earlier);

    let mut resilver = only("resilver-running", Kind::Resilver);
    task::attribute(&mut resilver, &active, None);
    assert_eq!(resilver.origin, Origin::External);
}

#[test]
fn the_journal_names_only_the_unit_that_had_just_started() {
    let report = report();
    let units = report["journal"][3]["stdout"].as_str().unwrap();
    let recorded = task::history(ok(""), ok(units)).unwrap();
    let unit = Some(Origin::Unit("zfs-scrub@tank.service".into()));
    let scrub = only("timer-scrub-finished", Kind::Scrub);
    assert_eq!(task::starter(&scrub, &recorded), unit);
    assert_eq!(task::starter(&scrub, &[]), None);
    // Started by hand, before the unit or after its end.
    for by_hand in [1_797_626_685, 1_797_626_783] {
        let mut scrub = scrub.clone();
        scrub.started_at = Some(by_hand);
        assert_eq!(task::starter(&scrub, &recorded), None, "{by_hand}");
    }
    // Without an end, as after a crash, only the time tells.
    let started = &recorded[..1];
    for (after, expected) in [(0, &unit), (60, &unit), (61, &None)] {
        let mut scrub = scrub.clone();
        scrub.started_at = Some(1_797_626_690 + after);
        assert_eq!(&task::starter(&scrub, started), expected, "{after}");
    }
    let failed = r#"{"__REALTIME_TIMESTAMP":"1797626690600000","_UID":"0","_PID":"1","MESSAGE_ID":"d9b373ed55a64feb8242e02dbe79a49c","UNIT":"zfs-scrub@tank.service"}"#;
    let failed = task::history(ok(""), ok(&format!("{units}{failed}\n"))).unwrap();
    let mut scrub = scrub;
    // A scrub of an empty pool ends in the second in which it began.
    assert_eq!(task::starter(&scrub, &failed), unit);
    scrub.started_at = Some(1_797_626_692);
    assert_eq!(task::starter(&scrub, &failed), None);
    let trim = only("trim-running", Kind::Trim);
    assert_eq!(task::starter(&trim, &recorded), None);
}

#[test]
fn units_lists_only_active_units() {
    let json = br#"[{"unit":"zfs-scrub@tank.service","load":"loaded","active":"active","sub":"running","description":"zpool scrub on tank"},
                    {"unit":"zfs-trim@tank.service","load":"loaded","active":"inactive","sub":"dead","description":"zpool trim on tank"}]"#;
    let capture = Capture::Success {
        stdout: json,
        stderr: b"",
    };
    assert_eq!(
        task::units(capture).unwrap(),
        ["zfs-scrub@tank.service".to_string()].into()
    );
    let empty = Capture::Success {
        stdout: b"[]",
        stderr: b"",
    };
    assert_eq!(task::units(empty).unwrap(), BTreeSet::new());
    let broken = Capture::Success {
        stdout: b"UNIT LOAD",
        stderr: b"",
    };
    assert_eq!(task::units(broken), Err(ReadError::InvalidOutput));
}

#[test]
fn history_merges_zed_and_unit_lines_by_time() {
    let report = report();
    let zed = report["journal"][2]["stdout"].as_str().unwrap();
    let units = report["journal"][3]["stdout"].as_str().unwrap();
    let entries = task::history(ok(zed), ok(units)).unwrap();
    assert!(entries.windows(2).all(|w| w[0].time <= w[1].time));
    let classes: Vec<_> = entries
        .iter()
        .filter_map(|e| e.class.as_deref())
        .filter(|c| c.starts_with("scrub_"))
        .collect();
    assert_eq!(
        classes,
        [
            "scrub_start",
            "scrub_paused",
            "scrub_abort",
            "scrub_start",
            "scrub_paused",
            "scrub_resume",
            "scrub_finish"
        ]
    );
    assert!(
        entries
            .iter()
            .filter(|e| e.class.is_some())
            .all(|e| e.pool.as_deref() == Some("tank"))
    );
    let unit = entries.iter().find(|e| e.source == "systemd").unwrap();
    assert_eq!(unit.unit.as_deref(), Some("zfs-scrub@tank.service"));
    assert!(
        entries
            .iter()
            .all(|e| e.source != "zed" || e.class.is_some())
    );
    let json = serde_json::to_value(&entries[0]).unwrap();
    assert!(json["time"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn denied_or_broken_history_is_an_error() {
    let zed = Capture::Error(ReadError::Denied);
    assert_eq!(task::history(zed, ok("")), Err(ReadError::Denied));
    assert_eq!(
        task::history(ok("not json"), ok("")),
        Err(ReadError::InvalidOutput)
    );
    // Binary messages arrive as arrays and are skipped.
    let binary = r#"{"__REALTIME_TIMESTAMP":"1","_UID":"0","MESSAGE":[1,2,3]}"#;
    assert_eq!(task::history(ok(binary), ok("")).unwrap(), []);
}

#[test]
fn journal_tags_and_arbitrary_message_text_are_not_trusted() {
    let zed = r#"{"__REALTIME_TIMESTAMP":"1","_UID":"1000","MESSAGE":"eid=2 class=scrub_start pool='forged'"}
{"__REALTIME_TIMESTAMP":"2","_UID":"0","MESSAGE":"eid=3 class=scrub_start pool='tank' extra=private"}"#;
    let unit = r#"{"__REALTIME_TIMESTAMP":"3","_UID":"0","_PID":"2","UNIT":"zfs-scrub@tank.service","MESSAGE":"private"}"#;
    let entries = task::history(ok(zed), ok(unit)).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].message, "eid=3 class=scrub_start");
    assert!(!serde_json::to_string(&entries).unwrap().contains("private"));
}

#[test]
fn task_json_keeps_guids_as_strings_and_times_as_utc() {
    let task = only("scrub-paused", Kind::Scrub);
    let json = serde_json::to_value(&task).unwrap();
    assert!(json["pool_guid"].is_string());
    assert_eq!(json["kind"], "scrub");
    assert_eq!(json["state"], "paused");
    assert_eq!(json["origin"], json!({"type": "unknown"}));
    assert!(json["actor"].is_null());
    assert!(json["started_at"].as_str().unwrap().ends_with('Z'));
    assert!(json["ended_at"].is_null());
}

#[test]
fn a_trim_counts_special_and_log_devices() {
    let status = include_str!(
        "../../../tests/fixtures/proxmox-9.3/openzfs-2.4.4/device-classes-trim-status.json"
    );
    let trim = |text: &str| {
        let found = task::parse(ok(text)).unwrap().tasks;
        assert_eq!(found.len(), 1, "{found:?}");
        found.into_iter().next().unwrap()
    };
    let done = trim(status);
    assert_eq!((done.kind, done.state), (Kind::Trim, State::Completed));
    // Two data disks, two special disks and the log.
    assert_eq!(done.total_bytes, 3 * 251_658_240 + 2 * 251_478_528);
    let mut doc: Value = serde_json::from_str(status).unwrap();
    doc["pools"]["classes"]["special"]["mirror-1"]["vdevs"]["/var/tmp/classes/c"]["trim_state"] =
        json!("ACTIVE");
    assert_eq!(trim(&doc.to_string()).state, State::Running);
}

fn pool_status(name: &str) -> &'static str {
    match name {
        "expanding" => include_str!(
            "../../../tests/fixtures/proxmox-9.3/openzfs-2.4.4/pool-expanding-status.json"
        ),
        "expanded" => include_str!(
            "../../../tests/fixtures/proxmox-9.3/openzfs-2.4.4/pool-expanded-status.json"
        ),
        _ => include_str!(
            "../../../tests/fixtures/proxmox-9.3/openzfs-2.4.4/pool-checkpoint-status.json"
        ),
    }
}

#[test]
fn a_raidz_expansion_is_a_task_beside_the_scrub() {
    let running = task::parse(ok(pool_status("expanding"))).unwrap().tasks;
    let [expansion] = running.as_slice() else {
        panic!("{running:?}")
    };
    assert_eq!(
        (expansion.kind, expansion.state),
        (Kind::Expansion, State::Running)
    );
    assert_eq!(expansion.id, "expansion-8299654741743763421-1798052753");
    assert_eq!(
        (expansion.done_bytes, expansion.total_bytes),
        (67_535_872, 315_102_208)
    );
    assert_eq!(expansion.ended_at, None);

    let waiting = pool_status("expanding").replace(
        r#""waiting_for_resilver": "0""#,
        r#""waiting_for_resilver": "1""#,
    );
    let waiting = task::parse(ok(&waiting)).unwrap().tasks;
    assert_eq!(waiting[0].state, State::Paused);

    // The scrub that follows an expansion is separate, and nothing is left to move.
    let done = task::parse(ok(pool_status("expanded"))).unwrap().tasks;
    let kinds: Vec<_> = done.iter().map(|t| (t.kind, t.state)).collect();
    assert_eq!(
        kinds,
        [
            (Kind::Scrub, State::Completed),
            (Kind::Expansion, State::Completed)
        ]
    );
    assert_eq!(
        (done[1].done_bytes, done[1].total_bytes),
        (300_832_256, 300_832_256)
    );
    assert_eq!(done[1].ended_at, Some(1_798_052_763));
}

#[test]
fn a_checkpoint_is_a_fact_of_the_pool() {
    let reading = task::parse(ok(pool_status("checkpoint"))).unwrap();
    assert_eq!(reading.tasks, []);
    let checkpoint = reading.facts["classes"].checkpoint.as_ref().unwrap();
    assert_eq!(
        (checkpoint.since, checkpoint.bytes),
        (Some(1_798_052_753), 89_088)
    );
    let without = task::parse(ok(pool_status("expanding"))).unwrap();
    let expected = task::Facts {
        trims: true,
        ..task::Facts::default()
    };
    assert_eq!(without.facts["classes"], expected);
}

#[test]
fn a_change_started_only_the_matching_work_that_began_with_it() {
    let scrub = only("scrub-running", Kind::Scrub);
    let begun = scrub.started_at.unwrap();
    let operation = Operation {
        id: "zino-1".into(),
        label: "Start scrub".into(),
        target: "tank".into(),
        account: "alice".into(),
        starts: Some(Kind::Scrub),
        outcome: Outcome::Completed,
        note: String::new(),
        native: None,
        started_at: Some(begun),
        ended_at: Some(begun),
    };
    assert!(operation.started(&scrub));
    let differs = |change: fn(&mut Operation)| {
        let mut other = operation.clone();
        change(&mut other);
        !other.started(&scrub)
    };
    assert!(differs(|o| o.outcome = Outcome::Unknown));
    assert!(differs(|o| o.starts = Some(Kind::Trim)));
    assert!(differs(|o| o.starts = None));
    assert!(differs(|o| o.target = "tank2".into()));
    // A scrub that was only resumed began earlier.
    assert!(differs(|o| {
        o.started_at = o.started_at.map(|at| at + 1);
        o.ended_at = o.started_at;
    }));
    assert!(differs(|o| {
        o.started_at = o.started_at.map(|at| at - 2);
        o.ended_at = o.started_at;
    }));
    assert!(differs(|o| o.ended_at = None));
    let undated = Task {
        started_at: None,
        ..scrub.clone()
    };
    assert!(!operation.started(&undated));
}
