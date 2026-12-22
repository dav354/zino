use super::{property::settable_now, snapshot::target, *};
use zfsui::helper::WithPassphrase;

fn films(properties: &[(Setting, &str)]) -> zfsui::change::Create {
    let mut plan = zfsui::change::Create {
        inherited: Vec::new(),
        parent: target("tank/media", "11342623268545973122"),
        name: "tank/media/films".into(),
        volume: None,
        encrypted: false,
        properties: properties
            .iter()
            .map(|(s, v)| (*s, (*v).to_owned()))
            .collect(),
    };
    let parent = &settable_now(&Fake::inventory(&["idle"]))["tank/media"];
    plan.inherited = plan.inheritance(parent).unwrap();
    plan
}

async fn make(root: &Fake, grant: &Grant, plan: zfsui::change::Create) -> Response {
    let body = serde_json::to_vec(&DatasetRequest::new(
        grant.clone(),
        DatasetOp::Create(WithPassphrase {
            plan,
            passphrase: None,
        }),
    ))
    .unwrap();
    helper::handle(root, false, &granted(Some(grant)), &body).await
}

/// Root's readings after `zfs create` added `name` as a copy of `tank/media/photos`.
fn created(root: &Fake, name: &str, edit: impl Fn(&mut serde_json::Value)) {
    let mut readings = Vec::new();
    for query in [Query::DatasetList, Query::Settable] {
        let Run::Success { stdout, .. } = root.readings.lock().unwrap()[&query].clone() else {
            panic!()
        };
        let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
        let mut record = doc["datasets"]["tank/media/photos"].clone();
        record["name"] = json!(name);
        record["properties"]["guid"]["value"] = json!("4242");
        doc["datasets"][name] = record;
        if query == Query::Settable {
            edit(&mut doc);
        }
        readings.push((query, common::ok(&serde_json::to_vec(&doc).unwrap())));
    }
    root.after_zfs.lock().unwrap().extend(readings);
}

#[tokio::test]
async fn a_filesystem_is_created_with_only_its_explicit_values() {
    let root = Fake::inventory(&["idle"]);
    let plan = films(&[(Setting::Atime, "off"), (Setting::Recordsize, "1048576")]);
    created(&root, "tank/media/films", |doc| {
        set_source(doc, "tank/media/films", "atime", "off", "LOCAL", "-");
        set_source(
            doc,
            "tank/media/films",
            "recordsize",
            "1048576",
            "LOCAL",
            "-",
        );
    });
    let response = make(&root, &media(), plan.clone()).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(
        root.commands(),
        [[
            "create",
            "-o",
            "atime=off",
            "-o",
            "recordsize=1048576",
            "--",
            "tank/media/films"
        ]]
    );
    // The same command reported back without the local values is unverified.
    let root = Fake::inventory(&["idle"]);
    created(&root, "tank/media/films", |_| {});
    assert_eq!(
        make(&root, &media(), plan).await.reason,
        Some(Reason::Unverified)
    );
}

#[tokio::test]
async fn create_plans_outside_the_grant_occupied_or_malformed_run_nothing() {
    let root = Fake::inventory(&["idle"]);
    let mut taken = films(&[]);
    taken.name = "tank/media/photos".into();
    let mut grandchild = films(&[]);
    grandchild.name = "tank/media/films/new".into();
    let mut outside = films(&[]);
    outside.parent = target("tank", "802567820450114399");
    outside.name = "tank/other".into();
    let mut replaced = films(&[]);
    replaced.parent.guid = "1".into();
    let mut volume_quota = films(&[(Setting::Quota, "1048576")]);
    volume_quota.volume = Some(zfsui::change::Volume {
        size: 16 << 20,
        block_size: Some(16 << 10),
    });
    let mut odd_size = films(&[]);
    odd_size.volume = Some(zfsui::change::Volume {
        size: (16 << 20) + 1,
        block_size: Some(16 << 10),
    });
    let mut option = films(&[]);
    option.name = "tank/media/-o".into();
    for (plan, reason) in [
        (taken, Reason::Exists),
        (grandchild, Reason::BadRequest),
        (outside, Reason::NotGranted),
        (replaced, Reason::Stale),
        (volume_quota, Reason::BadRequest),
        (odd_size, Reason::BadRequest),
        (films(&[(Setting::Quota, "none")]), Reason::BadRequest),
        (
            films(&[(Setting::Recordsize, "1048576"), (Setting::Atime, "off")]),
            Reason::BadRequest,
        ),
        (option, Reason::BadRequest),
    ] {
        let label = format!("{plan:?}");
        assert_eq!(
            make(&root, &media(), plan).await.reason,
            Some(reason),
            "{label}"
        );
    }
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@zstd_compress"]["value"] = json!("disabled");
    });
    assert_eq!(
        make(&root, &media(), films(&[(Setting::Compression, "zstd")]))
            .await
            .reason,
        Some(Reason::Unsupported)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn create_checks_the_grant_and_key_status_even_without_serve() {
    let root = Fake::inventory(&["idle"]);
    let grant = media();
    let body = serde_json::to_vec(&DatasetRequest::new(
        grant.clone(),
        DatasetOp::Create(WithPassphrase {
            plan: films(&[]),
            passphrase: None,
        }),
    ))
    .unwrap();
    for (read_only, active, expected) in [
        (true, Some(&grant), Reason::ReadOnly),
        (false, None, Reason::NotGranted),
        (false, Some(&whole_tank()), Reason::NotGranted),
    ] {
        assert_eq!(
            helper::handle(&root, read_only, &granted(active), &body)
                .await
                .reason,
            Some(expected)
        );
    }
    root.edit(Query::DatasetProperties, |doc| {
        set_source(doc, "tank/media", "encryption", "aes-256-gcm", "LOCAL", "-");
        set_source(doc, "tank/media", "keystatus", "unavailable", "NONE", "-");
    });
    assert_eq!(
        make(&root, &grant, films(&[])).await.reason,
        Some(Reason::Unsupported)
    );
    root.set(Query::DatasetProperties, Run::Error(ReadError::Denied));
    assert_eq!(
        make(&root, &grant, films(&[])).await.reason,
        Some(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());
}
