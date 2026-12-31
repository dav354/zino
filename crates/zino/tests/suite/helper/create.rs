use super::{property::settable_now, snapshot::target, *};
use zino_helper::WithPassphrase;

fn films(properties: &[(Setting, &str)]) -> zino_core::change::Create {
    let mut plan = zino_core::change::Create {
        inherited: Vec::new(),
        parent: target("tank/media", "11342623268545973122"),
        name: "tank/media/films".into(),
        volume: None,
        encrypted: false,
        mountpoint: None,
        properties: properties
            .iter()
            .map(|(s, v)| (*s, (*v).to_owned()))
            .collect(),
    };
    let parent = &settable_now(&Fake::inventory(&["idle"]))["tank/media"];
    plan.inherited = plan.inheritance(parent).unwrap();
    plan
}

fn body(grant: &Grant, plan: zino_core::change::Create) -> Vec<u8> {
    let passphrase = plan.encrypted.then(passphrase);
    let request = WithPassphrase { plan, passphrase };
    serde_json::to_vec(&DatasetRequest::new(
        grant.clone(),
        DatasetOp::Create(request),
    ))
    .unwrap()
}

fn passphrase() -> zino_core::change::Passphrase {
    serde_json::from_value(json!("fixture-not-a-real-key")).unwrap()
}

async fn make(root: &Fake, grant: &Grant, plan: zino_core::change::Create) -> Response {
    let body = body(grant, plan);
    helper::handle(root, false, &granted(Some(grant)), &body).await
}

/// Root's readings after `zfs create` added `name` as a copy of `tank/media/photos`.
fn created(root: &Fake, name: &str, edit: impl Fn(&mut serde_json::Value)) {
    let mut readings = Vec::new();
    for query in [Query::DatasetList, Query::Settable] {
        let Run::Success { stdout, .. } = root.reading(&query) else {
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
    root.after_all(readings);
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
    volume_quota.volume = Some(zino_core::change::Volume {
        size: 16 << 20,
        block_size: Some(16 << 10),
    });
    let mut odd_size = films(&[]);
    odd_size.volume = Some(zino_core::change::Volume {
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
    let body = body(&grant, films(&[]));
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

#[tokio::test]
async fn a_path_of_its_own_must_be_free_and_mounted() {
    let mut plan = films(&[]);
    plan.mountpoint = Some("/srv/films".into());
    for (at, source, mounted, reason) in [
        ("/srv/films", "LOCAL", "yes", None),
        ("/srv/films", "LOCAL", "no", Some(Reason::Unverified)),
        ("/srv/other", "LOCAL", "yes", Some(Reason::Unverified)),
        ("/srv/films", "RECEIVED", "yes", Some(Reason::Unverified)),
    ] {
        let root = Fake::inventory(&["idle"]);
        created(&root, "tank/media/films", |_| {});
        let copy = Fake::inventory(&["idle"]);
        copy.after_all(std::mem::take(&mut *root.after_zfs.lock().unwrap()));
        let listed = copy.after_zfs.lock().unwrap().remove(&Query::DatasetList);
        copy.set(Query::DatasetList, listed.unwrap());
        copy.edit(Query::DatasetList, |doc| {
            set_source(doc, "tank/media/films", "mountpoint", at, source, "-");
            doc["datasets"]["tank/media/films"]["properties"]["mounted"]["value"] = json!(mounted);
        });
        root.after_all(std::mem::take(&mut *copy.after_zfs.lock().unwrap()));
        root.after(Query::DatasetList, copy.reading(&Query::DatasetList));
        let response = make(&root, &media(), plan.clone()).await;
        assert_eq!(response.reason, reason, "{at} {source} {mounted}");
        let command = [
            "create",
            "-o",
            "mountpoint=/srv/films",
            "--",
            "tank/media/films",
        ];
        assert_eq!(root.commands(), [command]);
    }
    for reason in [Reason::MountpointInUse, Reason::UnsafeMountpoint] {
        let root = Fake::inventory(&["idle"]);
        *root.mountpoint.lock().unwrap() = Err(reason);
        let response = make(&root, &media(), plan.clone()).await;
        assert_eq!(response.reason, Some(reason));
        assert!(root.commands().is_empty());
    }
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::DatasetList, |doc| {
        set_source(doc, "tank", "mountpoint", "/srv/films", "LOCAL", "-");
    });
    let response = make(&root, &media(), plan.clone()).await;
    assert_eq!(response.reason, Some(Reason::MountpointInUse));
    plan.mountpoint = Some("/etc/films".into());
    let response = make(&root, &media(), plan).await;
    assert_eq!(response.reason, Some(Reason::BadRequest));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_volume_cannot_be_the_parent() {
    let root = Fake::inventory(&["idle"]);
    let mut plan = zino_core::change::Create {
        parent: target("tank/volume", ""),
        name: "tank/volume/disk".into(),
        volume: Some(zino_core::change::Volume {
            size: 16 << 20,
            block_size: None,
        }),
        ..films(&[])
    };
    let parent = &settable_now(&root)["tank/volume"];
    plan.parent.guid = parent.guid.to_string();
    plan.inherited = plan.inheritance(parent).unwrap();
    let response = make(&root, &whole_tank(), plan).await;
    assert_eq!(response.reason, Some(Reason::Stale));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn an_encrypted_filesystem_must_be_its_own_root_with_a_loaded_passphrase() {
    use common::helper::{ENCRYPTED, key_query, key_reading};
    const FILMS: &str = "tank/media/films";
    let plan = zino_core::change::Create {
        encrypted: true,
        ..films(&[])
    };
    for (case, property, value, reason) in [
        ("as planned", "keystatus", "available", None),
        (
            "another dataset has the name",
            "guid",
            "7",
            Some(Reason::Unverified),
        ),
        (
            "it uses its parent's key",
            "encryptionroot",
            ENCRYPTED,
            Some(Reason::Unverified),
        ),
        (
            "its key is not loaded",
            "keystatus",
            "unavailable",
            Some(Reason::Unverified),
        ),
        (
            "it uses a raw key",
            "keyformat",
            "raw",
            Some(Reason::Unverified),
        ),
        (
            "it reads its key from a file",
            "keylocation",
            "file:///root/key",
            Some(Reason::Unverified),
        ),
    ] {
        let root = Fake::inventory(&["idle"]);
        created(&root, FILMS, |_| {});
        let mut keys = key_reading(&root, "prompt", "on");
        let mut record = keys["datasets"][ENCRYPTED].clone();
        record["name"] = json!(FILMS);
        keys["datasets"][FILMS] = record;
        for (key, value) in [
            ("guid", "4242"),
            ("encryptionroot", FILMS),
            ("keystatus", "available"),
            (property, value),
        ] {
            set_source(&mut keys, FILMS, key, value, "NONE", "-");
        }
        root.after(key_query(), common::ok(&serde_json::to_vec(&keys).unwrap()));
        let response = make(&root, &media(), plan.clone()).await;
        assert_eq!(response.reason, reason, "{case}");
        let properties = [
            "encryption=on",
            "keyformat=passphrase",
            "keylocation=prompt",
        ];
        let mut expected = vec!["create"];
        expected.extend(properties.iter().flat_map(|p| ["-o", *p]));
        expected.extend(["--", FILMS]);
        assert_eq!(root.commands(), [expected], "{case}");
        assert_eq!(*root.secrets.lock().unwrap(), [Some(passphrase())]);
    }

    // Whoever typed the passphrase is gone.
    let root = Fake::inventory(&["idle"]);
    let mut request = body(&media(), plan);
    request.push(b'\n');
    let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut client, &request)
        .await
        .unwrap();
    drop(client);
    let scratch = Scratch::new();
    let listen = Listen {
        grants: Grants::dataset(media()),
        ..scratch.listen(own_uid())
    };
    let log = helper::answer(&root, &listen, server).await.unwrap();
    assert!(log.contains("result=not_allowed"), "{log}");
    assert!(root.commands().is_empty());
}
