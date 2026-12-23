use super::*;

/// `zino plan` against the same readings `serve` uses.
async fn cli(recorder: &Recorder, args: &[&str]) -> (u8, String, String) {
    let plan = zino::cli::Plan::parse(args).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = zino::cli::plan(recorder, &plan, &mut out, &mut err)
        .await
        .unwrap();
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// The preview's effect lines and command, as the browser shows them.
fn browser_lines(page: &str) -> Vec<String> {
    let mut lines: Vec<String> = page
        .split("<li>")
        .skip(1)
        .filter_map(|li| li.split_once("</li>").map(|(l, _)| l.to_owned()))
        .collect();
    let command = page.split("<pre data-command>").nth(1).unwrap();
    lines.push(command.split_once("</pre>").unwrap().0.to_owned());
    lines
}

#[tokio::test]
async fn the_terminal_shows_the_same_dataset_previews_as_the_browser() {
    let lab = start(Helper::Granting(Some(whole_tank())));
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-")
    });
    let cookie = session(&lab.router).await;
    for (form, path, args) in [
        (
            "/changes/property",
            "dataset=tank&property=compression&action=set&value=zstd",
            &["set", "tank", "compression=zstd"][..],
        ),
        (
            "/changes/property",
            "dataset=tank%2Fmedia&property=quota&action=set&value=none",
            &["set", "tank/media", "quota=none"],
        ),
        (
            "/changes/snapshot",
            "dataset=tank%2Fmedia&name=daily&recursive=on",
            &["snapshot", "tank/media@daily", "--recursive"],
        ),
    ] {
        let (status, page) = lab.post(form, Some(&cookie), path).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let (code, out, err) = cli(&lab.recorder, args).await;
        assert_eq!((code, err.as_str()), (0, ""), "{args:?}");
        for line in browser_lines(&page) {
            assert!(
                out.contains(&format!("  {line}\n")),
                "{args:?}: {line}\n{out}"
            );
        }
        assert!(out.contains("zino plan never applies."));
    }
    let (_, out, _) = cli(
        &lab.recorder,
        &["inherit", "tank/media/photos", "compression"],
    )
    .await;
    assert!(out.contains("sudo zino helper --datasets tank/media/photos"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn the_terminal_refuses_with_the_browser_reasons_and_exit_codes() {
    let lab = start(Helper::Granting(Some(whole_tank())));
    let cookie = session(&lab.router).await;
    lab.recorder.replace(
        Query::SnapshotTree("tank/media".into()),
        listing(&["tank/media/photos@taken"]),
    );
    for (form, body, args, reason) in [
        (
            "/changes/snapshot",
            "dataset=tank%2Fmedia&name=taken&recursive=on",
            &["snapshot", "tank/media@taken", "--recursive"][..],
            "Already exists: tank/media/photos@taken",
        ),
        (
            "/changes/property",
            "dataset=tank&property=compression&action=set&value=gzip",
            &["set", "tank", "compression=gzip"],
            "\"gzip\" is not a supported value for compression.",
        ),
        (
            "/changes/property",
            "dataset=tank&property=quota&action=inherit",
            &["inherit", "tank", "quota"],
            "quota is cleared with none, never inherited.",
        ),
        (
            "/changes/property",
            "dataset=tank%2Fmissing&property=atime&action=set&value=off",
            &["set", "tank/missing", "atime=off"],
            "Dataset tank/missing is not in the current reading.",
        ),
        (
            "/changes/snapshot",
            "dataset=tank%2Fmedia&name=-r",
            &["snapshot", "tank/media@-r"],
            "does not start with -",
        ),
        (
            "/changes/property",
            "dataset=tank&property=compression&action=set&value=lz4",
            &["set", "tank", "compression=lz4"],
            "The dataset already has this value and source.",
        ),
    ] {
        let (_, page) = lab.post(form, Some(&cookie), body).await;
        assert!(page.contains(&reason.replace('"', "&#34;")), "{page}");
        let (code, _, err) = cli(&lab.recorder, args).await;
        assert_eq!(code, zino::cli::REFUSED, "{args:?}");
        assert!(err.contains(reason), "{err}");
    }
    lab.recorder.replace(
        Query::Settable,
        Run::Error(zino_core::zpool::ReadError::Denied),
    );
    let (code, _, err) = cli(&lab.recorder, &["set", "tank", "atime=off"]).await;
    assert_eq!(code, zino::cli::FAILED);
    assert!(err.contains("Could not read dataset properties: denied."));
    assert!(lab.root.commands().is_empty());
}
