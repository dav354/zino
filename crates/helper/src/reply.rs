//! Check the wire response against the request before the browser reports success.

use std::time::Duration;

use super::{
    DatasetOp, DatasetRequest, DiskRequest, ParameterRequest, Payload, Reason, Request, Response,
    ScheduleRequest, SettingsRequest, ShareOp, ShareRequest, SignInRequest, UpgradeOp,
    UpgradeRequest,
};
use serde::Serialize;
use zino_core::accounts::{Person, valid_account_name};
use zino_core::config::PersonFile;
use zino_core::dataset::compare::MAX_DIFF_REPLY;
use zino_core::maintenance::Observed;
use zino_core::native::NativeText;
use zino_core::smart::Smart;

#[derive(Debug, PartialEq, Eq)]
pub struct Reply<T> {
    pub read_only: bool,
    pub result: Result<(), Reason>,
    /// A failed command may still have a useful reading.
    pub evidence: T,
    /// What that command said.
    pub native: Option<NativeText>,
}

pub trait Operation: Serialize {
    type Evidence;
    fn reply_limit(&self) -> u64 {
        super::socket::MAX_REPLY
    }
    fn client_timeout(&self) -> Duration {
        super::socket::CLIENT_TIMEOUT
    }
    /// The payload if it is the kind this request can receive, else `None`.
    fn evidence(&self, response: Response) -> Option<Self::Evidence>;
}

impl Response {
    pub(super) fn check<T: Operation>(self, request: &T) -> Option<Reply<T::Evidence>> {
        // Only a command that failed says something.
        let native = self.native.clone();
        if native.is_some() && self.ok() {
            return None;
        }
        Some(Reply {
            native,
            read_only: self.read_only,
            result: self.reason.map_or(Ok(()), Err),
            evidence: request.evidence(self)?,
        })
    }
}

impl Operation for Request {
    type Evidence = Option<Observed>;

    fn client_timeout(&self) -> Duration {
        if self.op == "hello" {
            super::socket::CLIENT_TIMEOUT
        } else {
            super::socket::WRITE_TIMEOUT
        }
    }

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        let applies = self.op == "hello" || !response.ok() || !response.read_only;
        let observed = match response.payload {
            Payload::None => None,
            Payload::Observed(observed) if self.op != "hello" => Some(observed),
            _ => return None,
        };
        // A task can finish before the helper reads its state back.
        applies.then_some(observed)
    }
}

impl Operation for DiskRequest {
    type Evidence = Option<Smart>;

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        match (response.ok(), response.payload) {
            (true, Payload::Smart(smart)) => Some(Some(smart)),
            (false, Payload::None) => Some(None),
            _ => None,
        }
    }
}

impl Operation for SignInRequest {
    type Evidence = Option<Person>;

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        match (response.ok(), response.payload) {
            (true, Payload::Person(person)) if valid_account_name(&person.name) => {
                Some(Some(person))
            }
            (false, Payload::None) => Some(None),
            _ => None,
        }
    }
}

impl Operation for ShareRequest {
    type Evidence = Payload;

    fn client_timeout(&self) -> Duration {
        match self.op.writes() {
            false => super::socket::CLIENT_TIMEOUT,
            true => super::socket::WRITE_TIMEOUT,
        }
    }

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        let ok = response.ok();
        let valid = match (&self.op, &response.payload) {
            (ShareOp::Scope, Payload::Scope(_)) => true,
            (ShareOp::NfsServer, Payload::NfsServer(_)) => ok,
            (ShareOp::Connections, Payload::Connections(_)) => ok,
            (ShareOp::SmbUsers, Payload::Accounts(_)) => ok,
            (ShareOp::MayChangePeople, Payload::None) => true,
            (op, Payload::None) if !op.writes() => !ok,
            (_, Payload::None) => !ok || !response.read_only,
            (
                ShareOp::Exports(_) | ShareOp::NfsSettings(_) | ShareOp::Samba(_),
                Payload::Refused(_),
            ) => !ok,
            _ => false,
        };
        valid.then_some(response.payload)
    }
}

impl Operation for ParameterRequest {
    type Evidence = Payload;

    fn client_timeout(&self) -> Duration {
        match self.writes() {
            false => super::socket::CLIENT_TIMEOUT,
            true => super::socket::WRITE_TIMEOUT,
        }
    }

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        let ok = response.ok();
        let valid = match &response.payload {
            Payload::None => !ok || !response.read_only,
            Payload::Refused(_) => !ok && self.writes(),
            _ => false,
        };
        valid.then_some(response.payload)
    }
}

impl Operation for SettingsRequest {
    /// `None` with every refusal.
    type Evidence = Option<PersonFile>;

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        let ok = response.ok();
        match response.payload {
            Payload::Settings(file) if ok => Some(Some(file)),
            Payload::None if !ok => Some(None),
            _ => None,
        }
    }
}

impl Operation for ScheduleRequest {
    type Evidence = Payload;

    fn client_timeout(&self) -> Duration {
        match self.writes() {
            false => super::socket::CLIENT_TIMEOUT,
            true => super::socket::WRITE_TIMEOUT,
        }
    }

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        let ok = response.ok();
        let valid = match &response.payload {
            Payload::None => !ok || !response.read_only,
            Payload::Refused(_) => !ok && self.writes(),
            _ => false,
        };
        valid.then_some(response.payload)
    }
}

impl Operation for UpgradeRequest {
    type Evidence = Payload;

    fn client_timeout(&self) -> Duration {
        match self.writes() {
            false => super::socket::CLIENT_TIMEOUT,
            true => super::socket::WRITE_TIMEOUT,
        }
    }

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        let ok = response.ok();
        let valid = match (&self.op, &response.payload) {
            (UpgradeOp::MayUpgrade(_), Payload::None) => !ok || !response.read_only,
            (UpgradeOp::Upgrade(_), Payload::None) => !ok,
            (UpgradeOp::Upgrade(plan), Payload::Upgraded(enabled)) if ok => {
                !response.read_only && *enabled == plan.enables
            }
            (UpgradeOp::Upgrade(plan), Payload::Upgraded(enabled)) => {
                enabled.iter().all(|feature| plan.enables.contains(feature))
            }
            _ => false,
        };
        valid.then_some(response.payload)
    }
}

impl Operation for DatasetRequest {
    type Evidence = Payload;

    fn client_timeout(&self) -> Duration {
        if self.op.writes() {
            super::socket::WRITE_TIMEOUT
        } else {
            super::socket::CLIENT_TIMEOUT
        }
    }

    fn reply_limit(&self) -> u64 {
        if matches!(self.op, DatasetOp::Compare(_)) {
            MAX_DIFF_REPLY
        } else {
            super::socket::MAX_REPLY
        }
    }

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        let ok = response.ok();
        if let DatasetOp::Job = self.op {
            return (ok && matches!(response.payload, Payload::Job(_))).then_some(response.payload);
        }
        if let DatasetOp::Scope = self.op {
            // A helper without dataset support refuses before it can answer a scope.
            let valid = match response.payload {
                Payload::Scope(_) => true,
                Payload::None => !ok,
                _ => false,
            };
            return valid.then_some(response.payload);
        }
        // Only the readings above succeed in a read-only helper.
        if ok && response.read_only {
            return None;
        }
        let valid = match (&self.op, &response.payload) {
            (_, Payload::None) => !ok || self.op.succeeds_without_payload(),
            (DatasetOp::Snapshot(plan), Payload::Created(created)) => {
                let names = plan.names();
                (!ok || names.len() == created.len())
                    && created
                        .iter()
                        .all(|(name, at)| names.contains(name) && *at <= 253_402_300_799)
            }
            (DatasetOp::Property(plan), Payload::Rows(rows)) => !ok || plan.verified(rows),
            (DatasetOp::Compare(_), Payload::Comparison(comparison)) => ok && comparison.valid(),
            (DatasetOp::RestorePreview(input), Payload::RestoreReview(review)) => {
                ok && &review.plan.input == input
                    && review.plan.file.supported()
                    && review.available_bytes >= review.plan.file.bytes
            }
            (DatasetOp::Key(op), Payload::Refused(left)) => {
                let mounts = op.plan.mounts();
                let known = |name: &String| mounts.iter().any(|(mounted, _)| mounted == name);
                !ok && left.iter().all(known)
            }
            (DatasetOp::Files(work), Payload::Job(Some(job))) => ok && &job.work == work,
            (DatasetOp::Restore(plan), Payload::Restored(bytes)) => ok && plan.file.bytes == *bytes,
            _ => false,
        };
        valid.then_some(response.payload)
    }
}

impl DatasetOp {
    /// Operations whose success is confirmed by the helper's readback alone.
    fn succeeds_without_payload(&self) -> bool {
        matches!(
            self,
            Self::Create { .. }
                | Self::Key { .. }
                | Self::Mountpoint(_)
                | Self::Clone(_)
                | Self::Destructive(_)
                | Self::StopJob(_)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ParameterOp, ScheduleOp};
    use zino_core::acl::Permissions;
    use zino_core::change::{Directory, FileAction, FileWork, Job, JobStep, Owner, Target};
    use zino_core::schedule::selftest::FileState;
    use zino_core::schedule::snapshots::{SnapshotPlan, Timer};

    #[test]
    fn a_refused_disk_reading_is_an_answer() {
        let refused = Response::refused(Reason::NotAllowed);
        assert_eq!(DiskRequest::new("tank", 7).evidence(refused), Some(None));
        let empty = Response::done(Payload::None);
        assert_eq!(DiskRequest::new("tank", 7).evidence(empty), None);
    }

    #[test]
    fn a_job_is_believed_only_for_the_requested_work() {
        let work = |guid: &str| FileWork {
            dataset: Target {
                name: "tank/media".into(),
                guid: guid.into(),
            },
            action: FileAction::Rewrite,
            copy_from: None,
            physical: false,
        };
        let job = |guid: &str| {
            Payload::Job(Some(Job {
                id: 1,
                work: work(guid),
                uid: 1000,
                person: None,
                step: JobStep::Preparing,
                changed: 0,
                failed: 0,
                result: None,
                native: None,
                ended_at: None,
            }))
        };
        let refused = |payload| Response::answer(Some(Reason::NotAllowed), payload);
        let start = DatasetRequest {
            op: DatasetOp::Files(work("7")),
            ..DatasetRequest::job()
        };
        assert_eq!(start.evidence(Response::done(job("7"))), Some(job("7")));
        assert_eq!(start.evidence(Response::done(job("8"))), None);
        assert_eq!(start.evidence(refused(job("7"))), None);
        let ask = DatasetRequest::job();
        assert_eq!(ask.evidence(Response::done(job("7"))), Some(job("7")));
        assert_eq!(ask.evidence(Response::done(Payload::None)), None);
        assert_eq!(ask.evidence(refused(job("7"))), None);
    }

    #[test]
    fn a_share_request_accepts_only_the_answers_to_its_operation() {
        let scope = ShareRequest::new(ShareOp::Scope);
        let owner = Owner {
            uid: 0,
            gid: 0,
            mode: 0o755,
        };
        let owner = Permissions::plain(owner);
        let change = ShareRequest::new(ShareOp::Directory(Box::new(Directory {
            dataset: Target {
                name: "tank".into(),
                guid: "1".into(),
            },
            mountpoint: "/tank".into(),
            before: owner.clone(),
            after: owner,
            enable: Vec::new(),
        })));
        let refused = || Response::refused(Reason::Stale);
        let read_only = |response| Response {
            read_only: true,
            ..response
        };
        assert_eq!(scope.evidence(refused()), Some(Payload::None));
        assert_eq!(scope.evidence(Response::done(Payload::None)), None);
        assert_eq!(change.evidence(refused()), Some(Payload::None));
        assert_eq!(change.evidence(read_only(refused())), Some(Payload::None));
        // Only one that changes nothing may answer this one read-only.
        let server = ShareRequest::new(ShareOp::NfsServer);
        assert_eq!(server.evidence(refused()), Some(Payload::None));
        assert_eq!(server.evidence(Response::done(Payload::None)), None);
        // A helper that refuses every change cannot have made one.
        let done = Response::done(Payload::None);
        assert_eq!(change.evidence(read_only(done)), None);
        assert_eq!(scope.client_timeout(), super::super::socket::CLIENT_TIMEOUT);
        assert_eq!(change.client_timeout(), super::super::socket::WRITE_TIMEOUT);
    }

    #[test]
    fn only_a_refused_write_names_what_is_left() {
        let left = || Payload::Refused(vec!["one".into()]);
        let refused = || Response::answer(Some(Reason::Stale), left());
        let snapshots = SnapshotPlan {
            dataset: "tank".into(),
            before: None,
            after: None,
            timer: Timer {
                enabled: false,
                active: false,
                failed: false,
                outdated: false,
            },
            files: [FileState::Absent; 2],
            last: true,
        };
        let ask = ScheduleRequest::new(ScheduleOp::MayChange);
        let change = ScheduleRequest::new(ScheduleOp::Snapshots(Box::new(snapshots)));
        assert_eq!(change.evidence(refused()), Some(left()));
        assert_eq!(change.evidence(Response::done(left())), None);
        assert_eq!(ask.evidence(refused()), None);
        let ask = ParameterRequest::new(ParameterOp::MayChange);
        assert_eq!(ask.evidence(refused()), None);
        assert_eq!(ask.evidence(Response::done(left())), None);
    }

    #[test]
    fn a_person_without_a_valid_name_does_not_sign_in() {
        let request = SignInRequest::new("ada".into(), "secret".to_owned().into());
        let person = |name: &str| {
            Response::done(Payload::Person(Person {
                name: name.into(),
                role: zino_core::accounts::Role::Viewer,
            }))
        };
        assert!(matches!(request.evidence(person("ada")), Some(Some(_))));
        for name in ["", "a\nb"] {
            assert_eq!(request.evidence(person(name)), None, "{name:?}");
        }
    }
}
