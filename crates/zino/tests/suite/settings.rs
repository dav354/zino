//! The settings of a person through the helper of the installed service.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use crate::common::guest;
use crate::common::helper::{Fake, Scratch};
use crate::common::lab::Lab;
use zino_core::config::{Change, File, Key, PERSON_FILE, PersonFile, Setting};
use zino_core::reason::Reason;
use zino_helper::{self as helper, Listen, SettingsOp, SettingsRequest};

fn lab(homes: Option<Scratch>, listen: impl FnOnce(Listen) -> Listen) -> Lab {
    let mut root = Fake::inventory(&["idle"]);
    root.homes = homes;
    Lab::start(guest(), root, |default| {
        Some(listen(Listen {
            sign_in: true,
            ..default
        }))
    })
}

fn homes() -> Scratch {
    let homes = Scratch::new();
    for person in ["ada", "vera", "oscar", "zino"] {
        fs::create_dir(homes.0.join(person)).unwrap();
    }
    homes
}

fn file(lab: &Lab, person: &str) -> PathBuf {
    let homes = lab.root.homes.as_ref().unwrap();
    homes.0.join(person).join(PERSON_FILE)
}

async fn ask(lab: &Lab, person: &str, op: SettingsOp) -> Result<PersonFile, Reason> {
    let request = SettingsRequest::new(person, op);
    let reply = helper::call(&lab.socket(), &request).await.unwrap();
    reply.result.map(|()| reply.evidence.unwrap())
}

fn nord(seen: Option<String>) -> SettingsOp {
    let change = Change::Set(Setting::Theme("nord"));
    SettingsOp::Save { seen, change }
}

#[tokio::test]
async fn each_person_has_a_file_and_a_viewer_too() {
    let lab = lab(Some(homes()), |listen| listen);
    for person in ["ada", "vera"] {
        let empty = ask(&lab, person, SettingsOp::Read).await;
        assert_eq!(empty, Ok(PersonFile::default()));
    }
    let saved = ask(&lab, "vera", nord(None)).await.unwrap();
    assert_eq!(saved.file, File::read("[appearance]\ntheme = \"nord\"\n"));
    assert_eq!(ask(&lab, "vera", SettingsOp::Read).await, Ok(saved.clone()));
    assert!(!file(&lab, "ada").exists());

    fs::write(file(&lab, "vera"), "# by hand\n").unwrap();
    let seen = saved.version;
    assert_eq!(ask(&lab, "vera", nord(seen)).await, Err(Reason::Stale));
    assert_eq!(
        fs::read_to_string(file(&lab, "vera")).unwrap(),
        "# by hand\n"
    );

    let seen = ask(&lab, "vera", SettingsOp::Read).await.unwrap().version;
    let seen = ask(&lab, "vera", nord(seen)).await.unwrap().version;
    let change = Change::Reset(Key::Theme);
    let reset = ask(&lab, "vera", SettingsOp::Save { seen, change }).await;
    assert_eq!(reset.unwrap().file, File::default());

    let log = lab.log.lock().unwrap().join("\n");
    assert!(
        log.contains("person=vera op=settings.save key=Theme result=done"),
        "{log}"
    );
    assert!(log.contains("result=stale"));
    // Each page reads them.
    assert!(!log.contains("settings.read"), "{log}");
}

#[tokio::test]
async fn only_who_may_sign_in_has_settings() {
    let service = lab(Some(homes()), |listen| listen);
    for person in ["oscar", "zino", "nobody-here"] {
        for op in [SettingsOp::Read, nord(None)] {
            assert_eq!(
                ask(&service, person, op).await,
                Err(Reason::NotAllowed),
                "{person}"
            );
        }
    }
    // A name is only looked up, it never becomes a path.
    assert_eq!(
        ask(&service, "../ada", SettingsOp::Read).await,
        Err(Reason::NotAllowed)
    );
    assert_eq!(
        ask(&service, "", SettingsOp::Read).await,
        Err(Reason::BadRequest)
    );
    // Without the service nobody needs the helper for this.
    let own = lab(Some(homes()), |listen| Listen {
        sign_in: false,
        ..listen
    });
    assert_eq!(ask(&own, "ada", nord(None)).await, Err(Reason::NotAllowed));
    let read_only = lab(Some(homes()), |listen| Listen {
        read_only: true,
        ..listen
    });
    assert!(ask(&read_only, "ada", SettingsOp::Read).await.is_ok());
    assert_eq!(
        ask(&read_only, "ada", nord(None)).await,
        Err(Reason::ReadOnly)
    );
    assert!(!file(&read_only, "ada").exists());
}

#[tokio::test]
async fn a_home_or_a_file_that_cannot_be_used() {
    let away = lab(None, |listen| listen);
    for op in [SettingsOp::Read, nord(None)] {
        assert_eq!(
            ask(&away, "ada", op).await,
            Err(Reason::SettingsUnreachable)
        );
    }
    let lab = lab(Some(homes()), |listen| listen);
    fs::create_dir_all(file(&lab, "ada").parent().unwrap()).unwrap();
    fs::write(file(&lab, "ada"), "[appearance\n").unwrap();
    let broken = ask(&lab, "ada", SettingsOp::Read).await.unwrap();
    assert_eq!(broken.file.problems.len(), 1);
    let refused = ask(&lab, "ada", nord(broken.version)).await;
    assert_eq!(refused, Err(Reason::SettingsUnclear));

    // A directory on the way that leads to a place without rights for this.
    symlink(
        "/proc/self",
        lab.root.homes.as_ref().unwrap().0.join("vera/.config"),
    )
    .unwrap();
    let refused = ask(&lab, "vera", nord(None)).await;
    assert_eq!(refused, Err(Reason::SettingsUnreachable));
}
