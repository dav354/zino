//! The settings of a person through the helper of the installed service.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;

use axum::http::StatusCode;

use crate::common::guest;
use crate::common::helper::{Fake, Scratch};
use crate::common::lab::Lab;
use crate::common::nas::{self, Nas};
use crate::common::router::{Pam, post, session_of, text};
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

fn root_of(page: &str) -> &str {
    let start = page.find("<html").unwrap();
    &page[start..start + page[start..].find('>').unwrap()]
}

fn assert_look(page: &str, theme: &str, text_size: &str) {
    let root = root_of(page);
    assert!(root.contains(&format!(r#"data-theme="{theme}""#)), "{root}");
    assert!(
        root.contains(&format!(r#"data-text-size="{text_size}""#)),
        "{root}"
    );
}

/// The version of the file that the page shows.
fn seen(page: &str) -> String {
    let (_, rest) = page.split_once(r#"name="seen" value=""#).unwrap();
    rest.split_once('"').unwrap().0.to_owned()
}

async fn choose(lab: &Lab, cookie: &str, choice: &str) -> (StatusCode, String) {
    let (_, page) = text(&lab.router, "/settings", Some(cookie)).await;
    let form = format!("{choice}&seen={}", seen(&page));
    post(&lab.router, "/settings/change", Some(cookie), &form, None).await
}

#[tokio::test]
async fn pages_arrive_with_the_settings_of_the_person() {
    let lab = lab(Some(homes()), |listen| listen);
    let host = "[appearance]\ntheme = \"dracula\"\ntext_size = \"small\"\n";
    fs::write(lab.host_file(), host).unwrap();
    // Nobody is signed in there.
    let (_, page) = text(&lab.router, "/login", None).await;
    assert_look(&page, "dracula", "small");

    let vera = session_of(&lab.router, "vera").await;
    let (_, page) = text(&lab.router, "/", Some(&vera)).await;
    assert_look(&page, "dracula", "small");
    // Also for a person who may only look.
    let (status, _) = choose(&lab, &vera, "key=theme&value=nord").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, page) = text(&lab.router, "/settings", Some(&vera)).await;
    assert_look(&page, "nord", "small");
    for source in ["~/.config/zino/config.toml", "/etc/zino/config.toml"] {
        assert!(
            page.contains(&format!("<td data-source>{source}</td>")),
            "{source}"
        );
    }

    // Another browser of the same person, another person, and the file changed by hand.
    let second = session_of(&lab.router, "vera").await;
    let (_, page) = text(&lab.router, "/host", Some(&second)).await;
    assert_look(&page, "nord", "small");
    let ada = session_of(&lab.router, "ada").await;
    let (_, page) = text(&lab.router, "/", Some(&ada)).await;
    assert_look(&page, "dracula", "small");
    fs::write(file(&lab, "vera"), "[appearance]\ntext_size = \"larger\"\n").unwrap();
    let (_, page) = text(&lab.router, "/", Some(&vera)).await;
    assert_look(&page, "dracula", "larger");

    let (status, _) = choose(&lab, &vera, "key=text_size&reset=on").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, page) = text(&lab.router, "/", Some(&vera)).await;
    assert_look(&page, "dracula", "small");
    assert_eq!(fs::read_to_string(lab.host_file()).unwrap(), host);
}

#[tokio::test]
async fn the_page_names_what_does_not_count_and_what_was_not_saved() {
    let lab = lab(Some(homes()), |listen| listen);
    fs::write(lab.host_file(), "[appearance]\ntheme = \"pink\"\n").unwrap();
    let ada = session_of(&lab.router, "ada").await;
    let (_, page) = text(&lab.router, "/settings", Some(&ada)).await;
    assert_look(&page, "system", "normal");
    assert!(page.contains("<code>/etc/zino/config.toml</code>, line 2: theme: “pink”"));

    for wrong in [
        "key=theme&value=pink",
        "key=grants&value=all",
        "key=favorites&value=x",
    ] {
        let (status, _) = choose(&lab, &ada, wrong).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
    }
    assert!(!file(&lab, "ada").exists());

    // Someone used an editor after the page was read.
    fs::create_dir_all(file(&lab, "ada").parent().unwrap()).unwrap();
    fs::write(file(&lab, "ada"), "[appearance]\ntheme = \"dark\"\n").unwrap();
    let form = "key=theme&value=nord&seen=";
    let (status, page) = post(&lab.router, "/settings/change", Some(&ada), form, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains(r#"data-reason="stale""#));
    assert_look(&page, "dark", "normal");

    fs::write(file(&lab, "ada"), "[appearance\n").unwrap();
    let (status, page) = choose(&lab, &ada, "key=theme&value=nord").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains(r#"data-reason="settings_unclear""#));
    assert!(page.contains("<code>~/.config/zino/config.toml</code>, line 1: This is no TOML"));

    let form = "key=theme&value=nord&seen=";
    let (status, _) = post(&lab.router, "/settings/change", None, form, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn without_a_home_the_settings_of_the_host_count() {
    let lab = lab(None, |listen| listen);
    fs::write(lab.host_file(), "[appearance]\ntheme = \"nord\"\n").unwrap();
    let ada = session_of(&lab.router, "ada").await;
    let (status, page) = text(&lab.router, "/settings", Some(&ada)).await;
    assert_eq!(status, StatusCode::OK);
    assert_look(&page, "nord", "normal");
    assert!(page.contains("Zino cannot read or write"));
    assert!(!page.contains("/settings/change"));
}

/// The names in the block of the favorites, and whether the list below still has them.
fn favorites(page: &str) -> Vec<String> {
    let Some((_, block)) = page.split_once(r#"data-section="favorites""#) else {
        return Vec::new();
    };
    let block = block.split("</table>").next().unwrap();
    let names = block.split(r#"<tr data-parameter=""#).skip(1);
    names
        .map(|row| row.split('"').next().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn favorites_stand_above_the_other_parameters() {
    let dir = Scratch::new();
    let nas = Arc::new(Nas::default());
    let router = nas::open_service(nas, Pam, &dir.0.join("nas"), 8080, |_| {}).await;
    let own = dir.0.join("nas/homes/vera").join(PERSON_FILE);
    let vera = session_of(&router, "vera").await;
    let mark = async |name: &str, on: &str| {
        let form = format!("name={name}&favorite={on}&search=");
        post(&router, "/host/favorite", Some(&vera), &form, None)
            .await
            .0
    };
    for name in ["zfs_txg_timeout", "zfs_arc_max"] {
        assert_eq!(mark(name, "on").await, StatusCode::SEE_OTHER);
    }
    let (_, page) = text(&router, "/host", Some(&vera)).await;
    assert_eq!(favorites(&page), ["zfs_txg_timeout", "zfs_arc_max"]);
    let (_, below) = page.split_once(r#"data-section="parameters""#).unwrap();
    assert!(!below.contains(r#"data-parameter="zfs_txg_timeout""#));

    // One that this module does not have stays in the file, and so does the comment.
    let file = "[host]\n# mine\nfavorites = [\"gone\", \"zfs_arc_max\"]\n";
    fs::write(&own, file).unwrap();
    let (_, page) = text(&router, "/host?search=zfs_txg", Some(&vera)).await;
    assert_eq!(favorites(&page), ["zfs_arc_max"]);
    assert_eq!(mark("zfs_arc_max", "off").await, StatusCode::SEE_OTHER);
    let left = fs::read_to_string(&own).unwrap();
    assert_eq!(left, "[host]\n# mine\nfavorites = [\"gone\"]\n");

    assert_eq!(mark("..%2Fx", "on").await, StatusCode::BAD_REQUEST);
    let ada = session_of(&router, "ada").await;
    let (_, page) = text(&router, "/host", Some(&ada)).await;
    assert!(favorites(&page).is_empty());
}
