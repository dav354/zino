//! The file restore form: the helper inspects both paths before a plan is stored.

use super::review::{prepare, present};
use crate::preview::{self, Refusal, Refused};
use crate::view;
use crate::view::snapshot::{RestoreFields, restored_name};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::datasets::inspect_restore;
use axum::extract::State;
use axum::response::Response;
use serde::Deserialize;
use std::sync::Arc;
use std::time::SystemTime;
use zino_core::dataset::{self, RestoreInput};
use zino_core::query::{Query, Runner};

const TITLE: &str = "Restore a file";

/// The form as submitted, or its address with the values to start from.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct RestoreForm {
    snapshot: String,
    /// From the root of the dataset, or as a full path of the live file.
    #[serde(default)]
    path: String,
    /// Empty for the old name with the date of the snapshot.
    #[serde(default)]
    name: String,
}

impl RestoreForm {
    fn dataset(&self) -> &str {
        let (dataset, _) = self.snapshot.split_once('@').unwrap_or_default();
        dataset
    }

    /// What the helper gets to check. Only the mountpoint is taken off; the rest stays as entered.
    fn input(&self, mounted: Option<&str>, date: &str) -> Result<RestoreInput, String> {
        let path = match (self.path.starts_with('/'), mounted) {
            (false, _) => self.path.as_str(),
            (true, None) => {
                return Err("The dataset is not mounted, so a full path leads nowhere.".into());
            }
            (true, Some(at)) => below(&self.path, at).ok_or_else(|| {
                format!("This path is not in the dataset, which is mounted at {at}.")
            })?,
        };
        let input = |name: &str| RestoreInput {
            snapshot: self.snapshot.clone(),
            path: path.into(),
            name: name.into(),
        };
        // Any valid name shows whether the path alone is the reason.
        if input("file").names().is_none() {
            return Err("Enter the path of one file, without parts such as `..`.".into());
        }
        let input = match self.name.as_str() {
            "" => input(&restored_name(path, date)),
            name => input(name),
        };
        match input.names() {
            Some(_) => Ok(input),
            None => Err("The new name must be one file name without a slash.".into()),
        }
    }
}

fn below<'a>(path: &'a str, mountpoint: &str) -> Option<&'a str> {
    path.strip_prefix(mountpoint.trim_end_matches('/'))?
        .strip_prefix('/')
}

/// When the snapshot was taken, as in `18 Dec`. Empty if that is unknown.
async fn date(runner: &impl Runner, form: &RestoreForm) -> String {
    let query = Query::Snapshots(form.dataset().into());
    let found = dataset::snapshots(runner.run(query).await.capture(), form.dataset(), false);
    let taken = found.ok().and_then(|all| all.get(&form.snapshot).copied());
    let day = taken.map(|taken| view::snapshot::day(taken, SystemTime::now()));
    day.unwrap_or_default()
}

pub(in crate::web) async fn restore_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<RestoreForm>,
) -> Result<Response, Response> {
    app.granted(&session.visit, form.dataset(), TITLE).await?;
    let date = date(&app.runner, &form).await;
    Ok(show(&app, &session, form, date, None).await)
}

async fn show<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    form: RestoreForm,
    date: String,
    refusal: Option<Refusal>,
) -> Response {
    let fields = RestoreFields {
        snapshot: form.snapshot,
        path: form.path,
        name: form.name,
        date,
    };
    let place = ("", TITLE);
    app.form(
        &session.visit,
        place,
        refusal,
        |found, frame, status, problem| {
            view::snapshot::restore(found, frame, status, fields, problem)
        },
    )
    .await
}

pub(in crate::web) async fn preview_restore<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<RestoreForm>,
) -> Result<Response, Response> {
    let dataset = form.dataset().to_owned();
    let grant = app.granted(&session.visit, &dataset, TITLE).await?;
    let date = date(&app.runner, &form).await;
    let mounted = app.mounted_at(&dataset).await;
    let planned = match form.input(mounted.as_deref(), &date) {
        Ok(input) => inspect_restore(&session.socket, &grant, input).await,
        Err(problem) => Err(preview::refuse(Refused::Invalid, problem)),
    };
    Ok(match prepare(&app.runner, planned).await {
        Ok(planned) => present(&app, &session, &dataset, planned, None, Some(grant), None).await,
        // Entered values stay in the form next to the reason.
        Err(refusal) => show(&app, &session, form, date, Some(refusal)).await,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(path: &str, name: &str, mounted: Option<&str>) -> Result<(String, String), String> {
        let form = RestoreForm {
            snapshot: "tank/media@daily".into(),
            path: path.into(),
            name: name.into(),
        };
        let input = form.input(mounted, "18 Dec")?;
        Ok((input.path, input.name))
    }

    #[test]
    fn a_full_path_loses_only_the_mountpoint() {
        let at = Some("/srv/media");
        let found = |path: &str| input(path, "x", at).map(|(path, _)| path);
        assert_eq!(found("/srv/media/a b/c.ods").unwrap(), "a b/c.ods");
        assert_eq!(found("a b/c.ods").unwrap(), "a b/c.ods");
        assert_eq!(input("/etc/x", "x", Some("/")).unwrap().0, "etc/x");
        for outside in ["/srv/mediafile", "/srv/media", "/etc/passwd"] {
            assert!(
                found(outside)
                    .unwrap_err()
                    .contains("mounted at /srv/media")
            );
        }
        for unsafe_path in [
            "/srv/media/../x",
            "/srv/media//x",
            "/srv/media/",
            "",
            "a/../b",
        ] {
            assert!(found(unsafe_path).unwrap_err().contains("path of one file"));
        }
        assert!(input("/a", "x", None).unwrap_err().contains("not mounted"));
    }

    #[test]
    fn an_empty_name_gets_the_date_of_the_snapshot() {
        let name = |path: &str, name: &str| input(path, name, None).map(|(_, name)| name);
        assert_eq!(name("a/taxes.ods", "").unwrap(), "taxes (18 Dec).ods");
        assert_eq!(name("a/taxes.ods", "old").unwrap(), "old");
        assert!(
            name("a/taxes.ods", "b/old")
                .unwrap_err()
                .contains("new name")
        );
    }
}
