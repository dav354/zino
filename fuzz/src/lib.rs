//! What every target shares: a small host in the shape of the recorded output, and the requests.

use std::sync::{LazyLock, Mutex};

use serde_json::{Value, json};
use zino_core::accounts::Role;
use zino_core::acl::Permissions;
use zino_core::change::{Owner, Passphrase, in_subtree};
use zino_core::dataset::{FileFacts, RestoreInput};
use zino_core::native::{NativeText, Wrote};
use zino_core::parameter::ModuleFiles;
use zino_core::parameter::change::{ARC_MAX, ARC_MIN, FIXED};
use zino_core::query::{Query, Run, Runner};
use zino_core::reason::Reason;
use zino_core::share::{EXPORTS, Files, NfsServer};
use zino_core::upgrade;
use zino_core::zpool::{Capture, ReadError};
use zino_helper::{Found, Grant, Mounted, Peer, Places, Publication, Root, Writing};
use zino_system::host::Secret;
use zino_system::own::TimerFiles;
use zino_system::pam::LoginError;

#[path = "../../crates/zino/tests/common/exports.rs"]
mod exports;
pub use exports::Exports;
#[path = "../../crates/zino/tests/common/module.rs"]
mod module;
pub use module::Module;
#[path = "../../crates/zino/tests/common/timers.rs"]
mod timers;
pub use timers::{ON, Timers};

/// The subtree that the helper may change.
pub const GRANT: &str = "tank/media";

pub fn grant() -> Grant {
    Grant {
        name: GRANT.into(),
        pool_guid: "1".into(),
        guid: "11".into(),
    }
}

fn plain(mode: u32) -> Permissions {
    let root = Owner {
        uid: 0,
        gid: 0,
        mode,
    };
    Permissions::plain(root)
}

pub fn success(stdout: &[u8]) -> Capture<'_> {
    Capture::Success {
        stdout,
        stderr: b"",
    }
}

pub fn block_on<F: Future>(future: F) -> F::Output {
    thread_local! {
        static RUNTIME: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            // A refused sign-in waits; here nobody has to.
            .start_paused(true)
            .build()
            .unwrap();
    }
    RUNTIME.with(|runtime| runtime.block_on(future))
}

/// Run `$check` with the type that the version of this request line selects.
#[macro_export]
macro_rules! with_request {
    ($line:expr, $request:ident => $check:expr) => {{
        use zino_helper::{
            DatasetRequest, DiskRequest, ParameterRequest, Request, ScheduleRequest, ShareRequest,
            SignInRequest, UpgradeRequest,
        };
        let line: &[u8] = $line;
        let version = serde_json::from_slice::<serde_json::Value>(line)
            .ok()
            .and_then(|request| request["version"].as_u64());
        macro_rules! check {
            ($type:ty) => {
                if let Ok($request) = serde_json::from_slice::<$type>(line) {
                    $check
                }
            };
        }
        match version {
            Some(1) => check!(Request),
            Some(2) => check!(DatasetRequest),
            Some(3) => check!(DiskRequest),
            Some(4) => check!(ShareRequest),
            Some(5) => check!(SignInRequest),
            Some(6) => check!(ParameterRequest),
            Some(7) => check!(ScheduleRequest),
            Some(9) => check!(UpgradeRequest),
            _ => {}
        }
    }};
}

/// One pool with a granted filesystem, two snapshots of it and a locked child.
pub struct Host {
    /// Which queries the fuzzer answers with `input` instead.
    replaced: fn(&Query) -> bool,
    input: Run,
    pub commands: Mutex<Vec<Vec<String>>>,
    exports: Mutex<Exports>,
    /// Made when a request first needs it, because it lives in real files.
    pub module: Mutex<Option<Module>>,
    /// The same for timers.
    pub timers: Mutex<Option<Timers>>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            replaced: |_| false,
            input: ok(b""),
            commands: Mutex::default(),
            exports: Mutex::new(Exports::new(&[(EXPORTS, "/srv/other *(ro)\n")])),
            module: Mutex::default(),
            timers: Mutex::default(),
        }
    }
}

impl Host {
    /// The same host, but `input` answers the queries that `which` selects.
    pub fn answering(which: fn(&Query) -> bool, input: &[u8]) -> Self {
        Self {
            replaced: which,
            input: ok(input),
            ..Self::default()
        }
    }

    pub fn with_files(self, files: Files) -> Self {
        self.exports.lock().unwrap().files = files;
        self
    }

    pub fn answer(&self, query: &Query) -> Run {
        if (self.replaced)(query) {
            return self.input.clone();
        }
        let pools = |command| document(command, "pools", &POOLS, |_| true);
        let datasets =
            |command, which: &dyn Fn(&str) -> bool| document(command, "datasets", &DATASETS, which);
        // Only the granted filesystem has any.
        let snapshots =
            |of: &dyn Fn(&str) -> bool| document("zfs list", "datasets", &SNAPSHOTS, |_| of(GRANT));
        let module = self.module.lock().unwrap();
        if let Some(timers) = &*self.timers.lock().unwrap()
            && let Some(text) = timers.read(query)
        {
            return ok(text.as_bytes());
        }
        match query {
            Query::Calendar(_) => timers::calendar(query).unwrap(),
            Query::ParameterMeanings | Query::ParameterOptions if module.is_some() => {
                module.as_ref().unwrap().read(query)
            }
            Query::PoolList => pools("zpool list"),
            Query::PoolFeatures => pools("zpool get"),
            Query::PoolStatus | Query::TaskStatus => pools("zpool status"),
            Query::DatasetList => datasets("zfs list", &|_| true),
            Query::Dataset(one) => datasets("zfs list", &|name| name == one),
            Query::DatasetProperties | Query::Settable | Query::Sharing | Query::Keys(_) => {
                datasets("zfs get", &|_| true)
            }
            Query::SettableOf(one)
            | Query::DefaultQuotas(one)
            | Query::AclTypes(one)
            | Query::AllProperties(one)
            | Query::Origin(one) => datasets("zfs get", &|name| name == one),
            Query::Snapshots(of) => snapshots(&|name| name == of),
            Query::SnapshotTree(root) => snapshots(&|name| in_subtree(name, root)),
            Query::SnapshotState { anchor, recursive } => {
                snapshots(&|name| name == anchor || *recursive && in_subtree(name, anchor))
            }
            Query::Bookmarks(_) => snapshots(&|_| false),
            Query::Diff { .. } => ok(b"M\t/mnt/media/a\n"),
            Query::DestroyPreview { target, .. } => {
                let text = match target.split_once('@') {
                    Some((dataset, names)) => names
                        .split(',')
                        .map(|name| format!("destroy\t{dataset}@{name}\n"))
                        .chain(["reclaim\t1\n".into()])
                        .collect(),
                    None => format!("destroy\t{target}\n"),
                };
                ok(text.as_bytes())
            }
            _ => Run::Error(ReadError::Unavailable),
        }
    }

    fn command(&self, args: Vec<String>) -> bool {
        self.commands.lock().unwrap().push(args);
        true
    }
}

fn ok(stdout: &[u8]) -> Run {
    Run::Success {
        stdout: stdout.into(),
        stderr: Vec::new(),
    }
}

fn properties<const N: usize>(values: [(&str, &str); N]) -> Value {
    let property = |(name, value): (&str, &str)| {
        let source = if value == "-" { "NONE" } else { "DEFAULT" };
        let property = json!({"value": value, "source": {"type": source, "data": "-"}});
        (name.to_owned(), property)
    };
    Value::Object(values.into_iter().map(property).collect())
}

/// Names with their record as JSON, serialized once.
type Records = LazyLock<Vec<(&'static str, String)>>;

fn document(command: &str, key: &str, records: &Records, which: impl Fn(&str) -> bool) -> Run {
    let chosen = records.iter().filter(|(name, _)| which(name));
    let chosen: Vec<_> = chosen
        .map(|(name, json)| format!("{name:?}:{json}"))
        .collect();
    let version = format!(r#"{{"command":"{command}","vers_major":0,"vers_minor":1}}"#);
    let records = chosen.join(",");
    ok(format!(r#"{{"output_version":{version},"{key}":{{{records}}}}}"#).as_bytes())
}

static POOLS: Records = LazyLock::new(|| {
    let disk = json!({
        "name": "sda", "guid": "2", "vdev_type": "disk", "state": "ONLINE", "path": "/dev/sda",
    });
    let root = json!({
        "name": "tank", "guid": "1", "vdev_type": "root", "state": "ONLINE", "vdevs": {"sda": disk},
    });
    let tank = json!({
        "name": "tank", "pool_guid": "1", "state": "ONLINE", "error_count": "0",
        "vdevs": {"tank": root},
        "properties": properties([
            ("guid", "1"),
            ("health", "ONLINE"),
            ("size", "9"),
            ("allocated", "4"),
            ("free", "5"),
            ("readonly", "off"),
            ("feature@lz4_compress", "active"),
            ("feature@zstd_compress", "enabled"),
            ("feature@large_blocks", "enabled"),
            ("feature@encryption", "enabled"),
            ("feature@fast_dedup", "disabled"),
        ]),
    });
    vec![("tank", tank.to_string())]
});

/// Every property that some query asks for; the parsers skip the others.
static DATASETS: Records = LazyLock::new(|| {
    let filesystem = |name: &'static str, guid, at, locked: bool| {
        let key = |set, unset| if locked { set } else { unset };
        let properties = properties([
            ("guid", guid),
            ("type", "filesystem"),
            ("used", "4096"),
            ("available", "1073741824"),
            ("referenced", "4096"),
            ("mounted", key("no", "yes")),
            ("mountpoint", at),
            ("canmount", "on"),
            ("volsize", "-"),
            ("compression", "on"),
            ("atime", "on"),
            ("recordsize", "131072"),
            ("sync", "standard"),
            ("quota", "0"),
            ("reservation", "0"),
            ("defaultuserquota", "0"),
            ("defaultgroupquota", "0"),
            ("readonly", "off"),
            ("origin", "-"),
            ("sharenfs", "off"),
            ("sharesmb", "off"),
            ("setuid", "on"),
            ("devices", "on"),
            ("acltype", "off"),
            ("encryption", key("aes-256-gcm", "off")),
            ("encryptionroot", key(name, "-")),
            ("keystatus", key("unavailable", "-")),
            ("keyformat", key("passphrase", "none")),
            ("keylocation", key("prompt", "none")),
        ]);
        let record = json!({
            "name": name, "type": "FILESYSTEM", "pool": "tank", "properties": properties,
        });
        (name, record.to_string())
    };
    vec![
        filesystem("tank", "10", "/mnt/tank", false),
        filesystem(GRANT, "11", "/mnt/media", false),
        filesystem("tank/media/private", "12", "/mnt/media/private", true),
    ]
});

static SNAPSHOTS: Records = LazyLock::new(|| {
    let snapshot = |full: &'static str, name, guid| {
        let record = json!({
            "name": full, "type": "SNAPSHOT", "pool": "tank", "dataset": GRANT,
            "snapshot_name": name, "createtxg": guid,
            "properties": properties([
                ("guid", guid),
                ("creation", "1766534400"),
                ("clones", "-"),
                ("userrefs", "0"),
                ("defer_destroy", "off"),
            ]),
        });
        (full, record.to_string())
    };
    vec![
        snapshot("tank/media@a", "a", "21"),
        snapshot("tank/media@b", "b", "22"),
    ]
});

impl Runner for Host {
    async fn run(&self, query: Query) -> Run {
        self.answer(&query)
    }

    async fn share_files(&self) -> Files {
        self.exports.lock().unwrap().files.clone()
    }
}

impl Root for Host {
    async fn status(&self) -> Run {
        self.answer(&Query::TaskStatus)
    }

    async fn read(&self, query: Query) -> Run {
        self.answer(&query)
    }

    async fn zpool(&self, args: Vec<String>, _: &Writing) -> Wrote {
        self.command(args);
        Ok(())
    }

    async fn zfs(&self, args: Vec<String>, _: Secret<'_, Passphrase>, _: &Writing) -> Wrote {
        if let Some(timers) = &mut *self.timers.lock().unwrap() {
            timers.run(&args);
        }
        self.command(args);
        Ok(())
    }

    async fn features(&self) -> upgrade::Host {
        let list = "encryption fast_dedup large_blocks lz4_compress zstd_compress\n";
        upgrade::Host {
            about: Ok(Default::default()),
            own: Ok(Default::default()),
            shipped: Ok([("openzfs-2.3".to_owned(), list.to_owned())].into()),
            mounts: Ok("/dev/sda1 / ext4 rw 0 0\n".into()),
        }
    }

    async fn schedule_files(&self) -> zino_core::schedule::Files {
        Timers::files()
    }

    fn timer_files(&self) -> std::io::Result<TimerFiles> {
        let mut timers = self.timers.lock().unwrap();
        let timers = timers.get_or_insert_with(|| Timers::new("tank"));
        timers.units.files()
    }

    async fn systemctl(&self, args: Vec<String>, _: &Writing) -> Wrote {
        self.timers.lock().unwrap().as_mut().unwrap().run(&args);
        self.command(args);
        Ok(())
    }

    async fn inspect_file(
        &self,
        _: RestoreInput,
        _: String,
        _: Option<Peer>,
    ) -> Result<FileFacts, Reason> {
        Ok(FileFacts {
            bytes: 7,
            uid: 1000,
            gid: 1000,
            mode: 0o644,
            mtime: 0,
            mtime_ns: 0,
            inode: 1,
            directory_dev: 1,
            directory_inode: 1,
        })
    }

    async fn stage_file(
        &self,
        input: RestoreInput,
        _: String,
        _: FileFacts,
        _: std::time::Instant,
        _: Option<Peer>,
    ) -> Result<Publication, Reason> {
        self.command(vec!["restore".into(), "--".into(), input.snapshot]);
        Ok(Publication::new(|_| Ok(())))
    }

    async fn share_files(&self) -> Files {
        Runner::share_files(self).await
    }

    async fn replace_exports(&self, text: Option<String>) -> bool {
        self.command(vec!["replace".into()]) && self.exports.lock().unwrap().replace(text)
    }

    async fn load_exports(&self, _: &Writing) -> Wrote {
        match self.exports.lock().unwrap().load() {
            true => Ok(()),
            false => Err(NativeText::read(b"exportfs: \x1b[1mno\n", true)),
        }
    }

    fn module_places(&self) -> Result<Places, Reason> {
        let parameters = [
            ("zfs_txg_timeout", "5", 0o644),
            ("zfs_sha256_impl", "cycle [fastest] generic", 0o644),
            ("zio_taskq_read", "fixed,1,8 null scale null", 0o644),
            ("zfs_arc_average_blocksize", "9", 0o444),
            (FIXED, "/etc/zfs/zpool.cache", 0o644),
            (ARC_MAX, "0", 0o644),
            (ARC_MIN, "0", 0o644),
        ];
        let module = Module::new(&parameters);
        let places = module.places();
        *self.module.lock().unwrap() = Some(module);
        places
    }

    async fn module_files(&self) -> ModuleFiles {
        self.module.lock().unwrap().as_ref().unwrap().files()
    }

    async fn write_parameter(
        &self,
        places: &Places,
        name: String,
        value: String,
        _: &Writing,
    ) -> bool {
        self.command(vec!["parameter".into(), name.clone(), value.clone()]);
        let mut module = self.module.lock().unwrap();
        module.as_mut().unwrap().set(places, &name, &value)
    }

    // The targets fuzz no operation that needs these.
    async fn restart_nfs(&self, _: &Writing) -> Wrote {
        Err(None)
    }

    async fn nfs_server(&self) -> Result<NfsServer, ReadError> {
        Err(ReadError::Unavailable)
    }

    async fn replace_nfs_conf(&self, _: Option<String>) -> bool {
        false
    }

    async fn try_shares(&self, _: String) -> Result<String, ReadError> {
        Err(ReadError::Unavailable)
    }

    async fn replace_shares(&self, _: Option<String>) -> bool {
        false
    }

    async fn load_shares(&self, _: Vec<String>, _: &Writing) -> Wrote {
        Err(None)
    }

    async fn smbpasswd(&self, _: Vec<String>, _: Secret<'_, Passphrase>, _: &Writing) -> Wrote {
        Err(None)
    }

    async fn change_people(&self, _: &'static str, _: Vec<String>, _: &Writing) -> Wrote {
        Err(None)
    }

    async fn check_mountpoint(&self, _: String) -> Result<(), Reason> {
        Ok(())
    }

    async fn permissions(&self, _: Mounted) -> Result<Permissions, Reason> {
        Ok(plain(0o755))
    }

    async fn set_permissions(
        &self,
        place: Mounted,
        _: zino_helper::Before,
        _: Permissions,
    ) -> Result<(), Reason> {
        self.command(vec!["own".into(), "--".into(), place.dataset]);
        Ok(())
    }

    async fn smart(&self, _: String) -> Run {
        ok(br#"{"smartctl":{"exit_status":0},"smart_support":{"available":true},"serial_number":"x"}"#)
    }

    async fn max_recordsize(&self) -> Option<u64> {
        Some(16 << 20)
    }

    async fn account(&self, name: String) -> Option<Found> {
        // No administrator, and a name that a log line must not take as it is.
        ["vera", "a b\n\u{e9}"]
            .contains(&name.as_str())
            .then_some(Found {
                uid: 4_000_000_001,
                name,
                role: Some(Role::Viewer),
            })
    }

    async fn verify(&self, _: String, password: Passphrase) -> Result<(), LoginError> {
        match password.bytes() {
            b"correct" => Ok(()),
            _ => Err(LoginError::Denied(7)),
        }
    }
}
