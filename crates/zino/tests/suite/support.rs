//! `zino support` on the invented NAS.

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use crate::common::nas::{Nas, Trouble};
use zino::support::{Contents, Installed, support};
use zino_core::query::{Query, Run, Runner};
use zino_core::zpool::ReadError;
use zino_system::host::About;

const SETTINGS: &str = "\
SERVE_OPTIONS=--origin https://files.kim.example
HELPER_OPTIONS=--datasets demo-media/photos --datasets \"demo-backup/off site\" --share
";

fn installed() -> Installed {
    Installed {
        about: About {
            system: Some("Debian GNU/Linux 13 (trixie)".into()),
            kernel: Some("6.12.43+deb13-amd64".into()),
            up: Some(90_000),
        },
        host: Some("cellar".into()),
        uid: 1000,
        usage: "Usage: zino serve\n       zino support",
        settings: Ok(SETTINGS.into()),
    }
}

const ALL: Contents = Contents {
    names: false,
    log: true,
};

async fn report(
    runner: impl Runner,
    installed: &Installed,
    contents: Contents,
) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = support(runner, installed, contents, &mut out, &mut err).await;
    assert_eq!(code.unwrap(), 0);
    (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// Whole words, so that `raw` is not found in `draw`.
fn words(text: &str) -> Vec<&str> {
    let word = |c: char| !c.is_alphanumeric() && c != '-' && c != '_';
    text.split(word).collect()
}

#[tokio::test]
async fn the_report_names_nothing_and_still_says_what_is_wrong() {
    let nas = Arc::new(Nas::with_drives());
    let (text, err) = report(nas.clone(), &installed(), ALL).await;
    let Run::Success { stdout, .. } = nas.run(Query::DatasetList).await else {
        panic!("no datasets");
    };
    let listed: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    let listed = listed["datasets"].as_object().unwrap();
    let parts = listed.keys().flat_map(|name| name.split('/'));
    let more = [
        "cellar",
        "kim",
        "alex",
        "ada",
        "diary",
        "plans",
        "secret-plans",
        "WCC7K1AB2CD3",
        "raw",
    ];
    let found = words(&text);
    // One dataset is called like the program, which says nothing about the host.
    for name in parts.chain(more).filter(|name| *name != "zino") {
        assert!(!found.contains(&name), "{name}");
    }
    for part in ["off site", "192.168", "example", "WD-WCC", "/srv"] {
        assert!(!text.contains(part), "{part}");
    }
    for wanted in [
        "  System          Debian GNU/Linux 13 (trixie)\n",
        "  systemd         systemd 257 (257.9-1~deb13u1)\n",
        "  zino-helper.service        loaded failed failed enabled, ended with exit-code 2, restarted 3 times\n",
        "  zino.service               loaded active running enabled, 1 drop-in\n",
        // The typing error is the reason, so it must stay.
        " --share\n",
        "  SERVE_OPTIONS   --origin https://host",
        "DEGRADED, 6.0 TiB of 8.0 TiB allocated\n",
        "FAULTED  0/0/214\n",
        " filesystems, ",
        "SMB from other files, active, not mounted\n",
        "Commands\n",
        "zpool status -j",
        "property=atime result=done\n",
        "  zino: unknown option\n",
    ] {
        assert!(text.contains(wanted), "{wanted}");
    }
    assert!(!text.contains("Usage:"), "the usage is no news");
    assert!(err.contains("Read it before you show"));
}

#[tokio::test]
async fn one_dataset_has_one_placeholder_everywhere() {
    let (text, _) = report(Arc::new(Nas::default()), &installed(), ALL).await;
    let after = |start: &str| {
        let rest = text
            .split(start)
            .nth(1)
            .unwrap_or_else(|| panic!("{start}"));
        rest.split_whitespace().next().unwrap().to_owned()
    };
    let option = after("HELPER_OPTIONS  --datasets ");
    assert!(option.starts_with("pool"), "{option}");
    assert_eq!(after("op=dataset.set dataset="), option);
    let child = after("zino: --datasets ");
    assert!(child.starts_with(&format!("{option}/data")), "{child}");
}

#[tokio::test]
async fn names_and_the_log_are_a_choice() {
    let contents = Contents {
        names: true,
        log: false,
    };
    let (text, err) = report(Arc::new(Nas::default()), &installed(), contents).await;
    assert!(text.contains("--datasets demo-media/photos"));
    assert!(!text.contains("Log of Zino") && !text.contains("journalctl"));
    assert!(err.is_empty(), "{err}");
}

/// No command answers with anything but this error.
struct Broken(ReadError);

impl Runner for Broken {
    async fn run(&self, _: Query) -> Run {
        Run::Error(self.0)
    }
}

#[tokio::test]
async fn a_host_where_nothing_works_still_gives_a_report() {
    let bare = Installed {
        about: About::default(),
        host: None,
        settings: Err(ErrorKind::NotFound),
        ..installed()
    };
    let (text, _) = report(Broken(ReadError::Denied), &bare, ALL).await;
    for wanted in [
        "Zino is not installed as a service.",
        "This account may not read it. As root: runuser -u zino -- zino support",
        "Pools\n  Not read: ",
        "Units\n  Not read: ",
    ] {
        assert!(text.contains(wanted), "{wanted} in {text}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_command_that_hangs_is_named_and_holds_up_nothing_else() {
    let nas = Nas::default();
    nas.trouble(Trouble {
        slow: Some((Query::PoolFeatures, Duration::from_secs(9))),
        silent: vec![Query::DatasetList],
        ..Trouble::default()
    });
    let (text, _) = report(Arc::new(nas), &installed(), ALL).await;
    assert!(text.contains("Datasets\n  Not read: The query failed."));
    let commands = text.split("Commands\n").nth(1).unwrap();
    assert!(
        commands
            .trim_start()
            .split(" ms")
            .nth(1)
            .unwrap()
            .contains("zpool get -j all"),
        "{commands}"
    );
}
