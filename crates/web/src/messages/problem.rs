//! What a refused review or a failed Apply means for the operator.

use super::{Kind, Start, helper_command, reason};
use crate::preview::{Refused, listed};
use crate::workflow::{Access, PassphraseProblem, Problem};
use zino_core::format::quote;
use zino_core::native::NativeText;
use zino_core::reason::Reason;
use zino_core::task::Outcome;

/// Why the helper cannot take changes of `kind` on `target`, and what would let it.
pub(crate) fn access(access: &Access, kind: Kind, target: &str, start: Start) -> String {
    if let Access::Refused(refused) = access
        && let Some(text) = not_granted(*refused, target, start)
    {
        return text;
    }
    if start == Start::Service
        && let Some(text) = service(access, target)
    {
        return text;
    }
    let start = helper_command(kind, target);
    match access {
        Access::ServeReadOnly => "Zino was started read-only.".into(),
        Access::NotRunning if kind == Kind::Maintenance => format!(
            "No helper is running for your account. Start it in a second terminal with `{start}`, then preview again."
        ),
        Access::NotRunning => {
            let what = match kind {
                Kind::Shares => "shares",
                Kind::Accounts => "SMB accounts",
                Kind::People => "accounts and groups",
                Kind::Parameters => "module parameters",
                Kind::Schedules => "schedules",
                Kind::Upgrade => "the features of this pool",
                _ => "this dataset",
            };
            format!(
                "No helper is running for your account. To change {what}, start `{start}` in a second terminal."
            )
        }
        Access::NoAnswer => "The helper did not answer.".into(),
        Access::Outdated => format!(
            "The running helper is too old for this. Restart it from the same Zino build with `{start}`."
        ),
        Access::HelperReadOnly => reason(Reason::ReadOnly, kind).into(),
        Access::Refused(refused) => reason(*refused, kind).into(),
        Access::MaintenanceOnly => format!(
            "The running helper allows only scrub and TRIM. Restart it with `{start}` to change this dataset."
        ),
        Access::Outside(grants) => format!(
            "The running helper allows changes only in {} and {} descendants.",
            grants.join(", "),
            if grants.len() == 1 { "its" } else { "their" }
        ),
        Access::NoScope => "The helper did not return its scope.".into(),
    }
}

/// Which option is missing and where it belongs. The others of the helper are not known here,
/// and a whole command would drop them.
fn not_granted(refused: Reason, target: &str, start: Start) -> Option<String> {
    let (what, option, place) = match refused {
        Reason::SharesNotGranted => ("shares", "--shares", "the datasets and any `--restore`"),
        Reason::SmbUsersNotGranted => ("SMB accounts", "--smb-users", "`--shares`"),
        Reason::PeopleNotGranted => (
            "accounts and groups",
            "--accounts",
            "`--shares` and any `--smb-users`",
        ),
        Reason::SchedulesNotGranted => {
            let place = " after all options about datasets";
            return Some(missing("schedules", "--schedules", place, start));
        }
        Reason::UpgradeNotGranted => {
            let option = format!("--pool-upgrade {target}");
            let place = " after all options about datasets and any `--schedules`";
            return Some(missing("the features of this pool", &option, place, start));
        }
        Reason::ParametersNotGranted => {
            let last = " after all other options";
            return Some(missing(
                "module parameters",
                "--module-parameters",
                last,
                start,
            ));
        }
        _ => return None,
    };
    Some(missing(what, option, &format!(" after {place}"), start))
}

fn missing(what: &str, option: &str, place: &str, start: Start) -> String {
    let needs = match start {
        Start::Terminal => format!("Start it again with `{option}`{place}."),
        Start::Service => format!(
            "HELPER_OPTIONS in /etc/default/zino needs `{option}`{place}. Run `systemctl restart zino-helper` as root afterwards."
        ),
    };
    format!("The helper does not change {what}.\n{needs}")
}

/// What differs when systemd runs the helper: a unit to start and a file with its options.
fn service(access: &Access, target: &str) -> Option<String> {
    Some(match access {
        Access::NotRunning => "The helper is not running. Start it as root with `systemctl start zino-helper`. `systemctl status zino-helper` shows why it stopped.".into(),
        Access::Outdated => "The running helper is too old for this. Restart it as root with `systemctl restart zino-helper`.".into(),
        Access::MaintenanceOnly => {
            missing("datasets", &format!("--datasets {}", quote(target)), "", Start::Service)
        }
        _ => return None,
    })
}

fn access_code(access: &Access) -> String {
    match access {
        Access::ServeReadOnly => "serve_read_only",
        Access::NotRunning => "helper_missing",
        Access::NoAnswer => "helper_silent",
        Access::Outdated => "helper_outdated",
        Access::HelperReadOnly => "read_only",
        Access::Refused(reason) => return reason.code(),
        Access::MaintenanceOnly => "maintenance_only",
        Access::Outside(_) => "outside_grant",
        Access::NoScope => "no_scope",
    }
    .into()
}

fn planning_code(kind: Refused) -> &'static str {
    match kind {
        Refused::ReadFailed => "read_failed",
        Refused::NotFound => "not_found",
        Refused::Invalid => "invalid",
        Refused::Conflict => "conflict",
    }
}

/// How the task list reports an applied change.
pub(crate) fn outcome(
    result: Result<&(), &Problem>,
    kind: Kind,
    target: &str,
    start: Start,
) -> (Outcome, String, Option<NativeText>) {
    match result {
        Ok(()) => (Outcome::Completed, String::new(), None),
        Err(failure) => (
            match unanswered(failure) {
                true => Outcome::Unknown,
                false => Outcome::Failed,
            },
            text(failure, kind, target, start),
            failure.native().cloned(),
        ),
    }
}

fn unanswered(problem: &Problem) -> bool {
    match problem {
        // The command ran, but nobody saw its result.
        Problem::UnknownOutcome | Problem::Helper(Reason::Unverified, _) => true,
        Problem::Partial { cause, .. } => unanswered(cause),
        _ => false,
    }
}

/// The text of a problem with an operation of `kind` on `target`.
pub(crate) fn text(problem: &Problem, kind: Kind, target: &str, start: Start) -> String {
    match problem {
        Problem::Access(denied) => access(denied, kind, target, start),
        Problem::Planning(refusal) => refusal.problem.clone(),
        Problem::OutsideGrant(grant) => {
            format!("The target must be inside {grant}. Nothing was planned.")
        }
        Problem::TooLarge => "The plan names too many datasets or files for one request. Choose a smaller subtree or shorter names. Nothing was planned.".into(),
        Problem::RequestTooLarge => "The request is too large. Nothing ran.".into(),
        Problem::NoPlan => "Could not create a plan. Nothing was planned.".into(),
        Problem::Expired => "The preview is older than two minutes. Nothing ran.".into(),
        Problem::Missing => "This plan was already applied, belongs to another session or no longer exists. Nothing ran.".into(),
        Problem::JobEnded => "This work is not running any more.".into(),
        Problem::Unconfirmed => "The typed name did not match. Nothing ran. Review the plan and type the name again.".into(),
        Problem::Passphrase(PassphraseProblem::Mismatch) if kind == Kind::Accounts => {
            "The passwords did not match. Nothing ran. Set the password again.".into()
        }
        Problem::Passphrase(PassphraseProblem::Invalid) if kind == Kind::Accounts => {
            "The password is too short, longer than 254 bytes or has control characters. Nothing ran. Set the password again.".into()
        }
        Problem::Passphrase(wrong) => match wrong {
            PassphraseProblem::Unexpected => "This plan does not accept a passphrase. Nothing ran.",
            PassphraseProblem::Repeated => "This plan accepts one passphrase. Nothing ran.",
            PassphraseProblem::Mismatch => {
                "The passphrases did not match. Nothing ran. Review the operation again."
            }
            PassphraseProblem::Invalid => {
                "Use a passphrase of 8 to 512 bytes with no control characters. Nothing ran. Review the operation again."
            }
        }
        .into(),
        Problem::Changed(Some(refusal)) => refusal
            .problem
            .replace("Nothing was planned.", "Nothing ran."),
        Problem::Changed(None) => reason(Reason::Stale, kind).into(),
        Problem::Helper(refused, _) => reason(*refused, kind).into(),
        Problem::NotRunning if start == Start::Service => {
            format!("{} Nothing ran.", access(&Access::NotRunning, kind, target, start))
        }
        Problem::NotRunning => "No helper is running for your account. Nothing ran.".into(),
        Problem::UnknownOutcome if kind == Kind::Maintenance => "The helper stopped or did not answer within two minutes; the outcome is unknown. Check the pool and the task panel before trying again.".into(),
        Problem::UnknownOutcome if kind == Kind::Upgrade => "The helper stopped or did not answer within two minutes. The upgrade may still be running; its outcome is unknown. Check the features of the pool before trying again.".into(),
        Problem::Partial { done, failed, skipped, cause } => {
            let unknown = unanswered(cause);
            // Only permissions and shares follow a creation.
            let (verb, kind) = match kind {
                Kind::Create if !done.is_empty() => ("Done", Kind::Shares),
                _ => ("Changed", kind),
            };
            let cause = text(cause, kind, target, start).replace(" Nothing ran.", "");
            let before = match done.as_slice() {
                [] => String::new(),
                done => format!("{verb}: {}. ", listed(done)),
            };
            let failed = match failed.strip_prefix("the ") {
                Some(name) if !unknown => &format!("The {name}"),
                _ => *failed,
            };
            let what = match unknown {
                true => format!("The outcome of {failed} is unknown"),
                false => format!("{failed} failed"),
            };
            let rest = match skipped.as_slice() {
                [] => String::new(),
                skipped => format!(" Not tried: {}.", listed(skipped)),
            };
            format!("{before}{what}: {cause}{rest}")
        }
        Problem::UnknownOutcome => "The helper stopped or did not answer within two minutes. The change may still be running; its outcome is unknown. Check the dataset before trying again.".into(),
    }
}

/// The stable code of a problem, rendered as `data-reason`.
pub(crate) fn code(problem: &Problem) -> String {
    match problem {
        Problem::Access(denied) => return access_code(denied),
        Problem::Planning(refusal) => {
            return refusal
                .reason
                .map_or_else(|| planning_code(refusal.kind).into(), Reason::code);
        }
        Problem::OutsideGrant(_) => "outside_grant",
        Problem::TooLarge | Problem::RequestTooLarge => "too_large",
        Problem::NoPlan => "no_plan",
        Problem::Expired => "expired",
        Problem::Missing => "plan_missing",
        Problem::Unconfirmed => "name_mismatch",
        Problem::JobEnded => "job_ended",
        Problem::Passphrase(wrong) => match wrong {
            PassphraseProblem::Unexpected => "passphrase_unexpected",
            PassphraseProblem::Repeated => "passphrase_repeated",
            PassphraseProblem::Mismatch => "passphrase_mismatch",
            PassphraseProblem::Invalid => "passphrase_invalid",
        },
        Problem::Changed(_) => "changed",
        Problem::Helper(refused, _) => return refused.code(),
        Problem::NotRunning => "helper_missing",
        Problem::UnknownOutcome => "unknown_outcome",
        Problem::Partial { cause, .. } => return code(cause),
    }
    .into()
}

/// Why there are no SMART values, for the page of a disk.
pub(crate) fn no_smart(access: &Access, start: Start) -> String {
    if start == Start::Service
        && let Some(text) = service(access, "")
    {
        return text;
    }
    let start = "sudo zino helper";
    match access {
        Access::ServeReadOnly => {
            "SMART values come from the helper, which a read-only Zino does not use.".into()
        }
        Access::NotRunning => {
            format!("SMART values need root. Start `{start}` in a second terminal, then refresh.")
        }
        Access::Outdated => format!(
            "The running helper cannot read SMART values. Restart it from the same Zino build with `{start}`."
        ),
        Access::Refused(Reason::TimedOut) => "The disk did not answer within 10 seconds.".into(),
        _ => "The helper could not read SMART values.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_step_is_not_called_failed() {
        let partial = Problem::Partial {
            done: vec!["atime"],
            failed: "quota",
            skipped: vec!["sync"],
            cause: Box::new(Problem::UnknownOutcome),
        };
        let (state, note, _) = outcome(Err(&partial), Kind::Property, "tank", Start::Terminal);
        assert_eq!(state, Outcome::Unknown);
        assert!(note.starts_with("Changed: atime. The outcome of quota is unknown: "));
        assert!(note.ends_with("Not tried: sync.") && !note.contains("failed"));
        let partial = Problem::Partial {
            done: vec!["the filesystem"],
            failed: "the permissions",
            skipped: Vec::new(),
            cause: Box::new(Problem::UnknownOutcome),
        };
        let (_, note, _) = outcome(Err(&partial), Kind::Create, "tank", Start::Terminal);
        assert!(note.contains(" The outcome of the permissions is unknown: "));
    }

    #[test]
    fn smb_accounts_have_their_own_words() {
        let start = access(&Access::NotRunning, Kind::Accounts, "", Start::Terminal);
        assert!(start.contains("SMB accounts") && start.contains("--smb-users"));
        for (wrong, words) in [
            (PassphraseProblem::Mismatch, "The passwords did not match"),
            (PassphraseProblem::Invalid, "The password is too short"),
        ] {
            let problem = Problem::Passphrase(wrong);
            assert!(text(&problem, Kind::Accounts, "", Start::Terminal).starts_with(words));
            assert!(!text(&problem, Kind::Key, "tank", Start::Terminal).contains("password"));
        }
    }

    #[test]
    fn a_change_nobody_confirmed_is_unknown_and_not_failed() {
        let told = |problem| outcome(Err(&problem), Kind::Snapshot, "tank", Start::Terminal).0;
        assert_eq!(told(Problem::UnknownOutcome), Outcome::Unknown);
        assert_eq!(
            told(Problem::Helper(Reason::Unverified, None)),
            Outcome::Unknown
        );
        assert_eq!(
            told(Problem::Helper(Reason::CommandFailed, None)),
            Outcome::Failed
        );
    }

    #[test]
    fn a_missing_helper_names_the_command_for_the_kind_of_change() {
        let told = |kind, target| access(&Access::NotRunning, kind, target, Start::Terminal);
        assert!(told(Kind::Maintenance, "").contains("`sudo zino helper`"));
        let shares = told(Kind::Shares, "tank/media");
        assert!(
            shares.contains(
                "To change shares, start `sudo zino helper --datasets tank/media --shares`"
            )
        );
        assert!(told(Kind::Shares, "").contains("--datasets DATASET --shares"));
        let dataset = told(Kind::Snapshot, "tank/media");
        assert!(
            dataset
                .contains("To change this dataset, start `sudo zino helper --datasets tank/media`")
        );
    }

    #[test]
    fn accounts_need_a_helper_that_was_allowed_to_change_them() {
        let text = access(&Access::NotRunning, Kind::People, "", Start::Terminal);
        assert!(text.contains("`sudo zino helper --datasets DATASET --shares --accounts`"));
        assert!(text.contains("change accounts and groups"));
    }

    #[test]
    fn a_service_is_named_with_the_file_of_its_options() {
        let told = |denied, kind, target| access(&denied, kind, target, Start::Service);
        let missing = told(Access::NotRunning, Kind::Shares, "tank");
        assert!(missing.contains("`systemctl start zino-helper`"));
        let failed = text(&Problem::NotRunning, Kind::Key, "tank", Start::Service);
        assert!(failed.starts_with(&missing) && failed.ends_with(" Nothing ran."));
        for (denied, kind, options) in [
            (
                Access::MaintenanceOnly,
                Kind::Snapshot,
                "--datasets tank/media",
            ),
            (
                Access::Refused(Reason::SharesNotGranted),
                Kind::Shares,
                "--shares` after the datasets and any `--restore",
            ),
            (
                Access::Refused(Reason::SmbUsersNotGranted),
                Kind::Accounts,
                "--smb-users` after `--shares",
            ),
            (
                Access::Refused(Reason::PeopleNotGranted),
                Kind::People,
                "--accounts` after `--shares` and any `--smb-users",
            ),
            (
                Access::Refused(Reason::ParametersNotGranted),
                Kind::Parameters,
                "--module-parameters` after all other options",
            ),
        ] {
            let text = told(denied, kind, "tank/media");
            let set = format!("HELPER_OPTIONS in /etc/default/zino needs `{options}");
            assert!(text.contains(&set), "{text}");
        }
        for denied in [Access::NotRunning, Access::Outdated] {
            assert!(!no_smart(&denied, Start::Service).contains("sudo"));
        }
        // Everything else has nothing to do with the start.
        assert_eq!(
            told(Access::NoAnswer, Kind::Shares, ""),
            "The helper did not answer."
        );
    }
}
