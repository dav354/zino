//! `zino support`: one text about this host for a bug report, without its names.
//!
//! It is built from known fields and never from raw output, so that nothing new of a native tool
//! can slip in. Only the lines of the journal are free text.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::{join, join_all, join5};
use tokio::time::Instant;

use zino_core::accounts::Names;
use zino_core::dataset::{DatasetKind, snapshots};
use zino_core::discovery::{Discovery, Vdev, discover};
use zino_core::format::{iec, plural, rfc3339};
use zino_core::query::{Query, Run, Runner};
use zino_core::redact::{Kind, Redactor};
use zino_core::share::{self, Files, Origin, Protocol, Servers, Shares, State};
use zino_core::support::{Unit, journal, options, setting, units};
use zino_core::zpool::ReadError;
use zino_system::host::{self, About};
use zino_web::messages::explain;

use crate::cli::{OK, clean};

const SETTINGS: &str = "/etc/default/zino";

/// What the report leaves in or out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contents {
    pub names: bool,
    pub log: bool,
}

/// What small files of the system say.
pub struct Installed {
    pub about: About,
    pub host: Option<String>,
    /// Who runs the command.
    pub uid: u32,
    /// Printed after a wrong option. In the log it only pushes out what matters.
    pub usage: &'static str,
    /// The file with the options of the services, or why it could not be read.
    pub settings: Result<String, io::ErrorKind>,
}

impl Installed {
    pub fn read(usage: &'static str) -> Self {
        let settings = std::fs::read_to_string(Path::new(SETTINGS));
        Self {
            about: About::read(),
            host: host::name(),
            uid: host::ids().0,
            usage,
            settings: settings.map_err(|error| error.kind()),
        }
    }
}

/// How one command went.
struct Reading {
    query: Query,
    took: Duration,
    /// The size of the output, or the error.
    result: Result<usize, ReadError>,
}

/// Remembers how long every command took.
struct Timed<R> {
    runner: R,
    readings: Mutex<Vec<Reading>>,
}

impl<R: Runner> Runner for Timed<R> {
    async fn run(&self, query: Query) -> Run {
        let began = Instant::now();
        let run = self.runner.run(query.clone()).await;
        let result = match &run {
            Run::Success { stdout, .. } => Ok(stdout.len()),
            Run::Error(error) => Err(*error),
        };
        let reading = Reading {
            query,
            took: began.elapsed(),
            result,
        };
        let mut readings = self.readings.lock().unwrap_or_else(PoisonError::into_inner);
        readings.push(reading);
        run
    }

    fn servers(&self) -> Servers {
        self.runner.servers()
    }

    async fn share_files(&self) -> Files {
        self.runner.share_files().await
    }
}

/// Everything that the host says about itself, in two rounds of queries at most.
struct Host {
    found: Discovery,
    shares: Shares,
    /// By pool.
    snapshots: BTreeMap<String, Result<usize, ReadError>>,
    users: Names,
    groups: Names,
    systemd: Run,
    /// `None` without a server.
    samba: Option<Run>,
    units: Result<Vec<Unit>, ReadError>,
    /// `None` if nobody wants it.
    log: Option<Result<Vec<(u64, String)>, ReadError>>,
    readings: Vec<Reading>,
}

impl Host {
    async fn read(runner: impl Runner, log: bool) -> Self {
        let runner = Timed {
            runner,
            readings: Mutex::default(),
        };
        let servers = runner.servers();
        let optional = async |wanted: bool, query| match wanted {
            true => Some(runner.run(query).await),
            false => None,
        };
        let programs = join5(
            runner.run(Query::SystemdVersion),
            optional(servers.smb, Query::SambaVersion),
            runner.run(Query::SupportUnits),
            optional(log, Query::OwnJournal),
            join(runner.run(Query::Users), runner.run(Query::Groups)),
        );
        let (found, (systemd, samba, units_run, log, (users, groups))) =
            join(discover(&runner), programs).await;
        let pools = found.pools.iter().flatten().map(|pool| pool.name.clone());
        let counts = pools.map(async |pool| {
            let run = runner.run(Query::SnapshotTree(pool.clone())).await;
            let count = snapshots(run.capture(), &pool, true).map(|all| all.len());
            (pool, count)
        });
        let (shares, counts) = join(
            share::observe(&runner, servers, found.datasets.as_ref().ok()),
            join_all(counts),
        )
        .await;
        let names = |run: &Run| Names::parse(run.capture()).unwrap_or_default();
        Self {
            shares,
            snapshots: counts.into_iter().collect(),
            users: names(&users),
            groups: names(&groups),
            systemd,
            samba,
            units: units(units_run.capture()),
            log: log.map(|run| journal(run.capture())),
            readings: (runner.readings.into_inner()).unwrap_or_else(PoisonError::into_inner),
            found,
        }
    }

    /// Learn every name before the first line is written, so that free text shows none of them.
    fn names(&self, installed: &Installed, keep: bool) -> Redactor {
        let mut names = Redactor::new(keep);
        for dataset in self.found.datasets.iter().flat_map(BTreeMap::keys) {
            names.dataset(dataset);
        }
        for pool in self.found.pools.iter().flatten() {
            names.name(Kind::Pool, &pool.name);
        }
        for share in &self.shares.shares {
            // The name of an export is its path.
            if share.protocol == Protocol::Smb {
                names.name(Kind::Share, &share.name);
            }
        }
        for (kind, list) in [(Kind::Person, &self.users), (Kind::Group, &self.groups)] {
            for name in list.people().into_iter().filter_map(|id| list.name(id)) {
                names.name(kind, name);
            }
        }
        if let Some(host) = &installed.host {
            names.name(Kind::Host, host);
        }
        names
    }
}

/// Print the report. A reading that fails is a part of it, so the command still succeeds.
pub async fn support(
    runner: impl Runner,
    installed: &Installed,
    contents: Contents,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    let host = Host::read(runner, contents.log).await;
    let mut names = host.names(installed, contents.names);
    let names = &mut names;
    writeln!(out, "Zino support report of {}", rfc3339(SystemTime::now()))?;
    writeln!(
        out,
        "{}",
        match contents.names {
            true => "It shows the names of this host.",
            false => "Names are replaced. The same placeholder is always the same name.",
        }
    )?;
    system(out, &host, installed, names)?;
    unit_states(out, &host.units, names)?;
    settings(out, &installed.settings, names)?;
    pools(out, &host.found, names)?;
    datasets(out, &host, names)?;
    shares(out, &host.shares)?;
    readings(out, &host.readings, names)?;
    let Some(log) = &host.log else {
        return Ok(OK);
    };
    writeln!(out, "\nLog of Zino, the last lines")?;
    match log {
        Ok(lines) if lines.is_empty() => writeln!(out, "  Empty.")?,
        Ok(lines) => {
            let usage = |line: &str| !line.is_empty() && installed.usage.lines().any(|l| l == line);
            for (micros, line) in lines.iter().filter(|(_, line)| !usage(line)) {
                let time = rfc3339(UNIX_EPOCH + Duration::from_micros(*micros));
                writeln!(out, "  {time}  {}", names.text(line))?;
            }
            writeln!(
                err,
                "zino: the log at the end is free text. Read it before you show the report to anybody, or leave it out with --no-log."
            )?;
        }
        Err(ReadError::Denied) => writeln!(
            out,
            "  This account may not read it. As root: runuser -u zino -- zino support"
        )?,
        Err(error) => writeln!(out, "  Not read: {}", explain(*error))?,
    }
    Ok(OK)
}

fn system(
    out: &mut impl Write,
    host: &Host,
    installed: &Installed,
    names: &mut Redactor,
) -> io::Result<()> {
    writeln!(out, "\nSystem")?;
    let mut line = |label: &str, value: &str| writeln!(out, "  {label:<15} {}", clean(value));
    line(
        "Zino",
        &format!("{} {}", env!("CARGO_PKG_VERSION"), std::env::consts::ARCH),
    )?;
    let about = &installed.about;
    // The name of a distribution looks like a dataset: `GNU/Linux`.
    line("System", about.system.as_deref().unwrap_or("unknown"))?;
    line(
        "Kernel",
        &names.text(about.kernel.as_deref().unwrap_or("unknown")),
    )?;
    if let Some(up) = about.up {
        line("Up", &zino_core::format::duration(up))?;
    }
    let versions = &host.found.versions;
    for (label, version) in [
        ("OpenZFS tools", &versions.userland),
        ("OpenZFS module", &versions.module),
    ] {
        match version {
            Ok(version) => line(label, version)?,
            Err(error) => line(label, explain(*error))?,
        }
    }
    line("systemd", &first_line(&host.systemd))?;
    let samba = host.samba.as_ref().map(first_line);
    line("Samba", samba.as_deref().unwrap_or("not installed"))?;
    let nfs = host.found.servers.nfs;
    line(
        "NFS server",
        if nfs { "installed" } else { "not installed" },
    )?;
    let account = host.users.name(installed.uid);
    line(
        "Run by",
        &account.map_or("unknown".into(), |name| names.name(Kind::Person, name)),
    )
}

fn first_line(run: &Run) -> String {
    match run {
        Run::Success { stdout, .. } => {
            let text = String::from_utf8_lossy(stdout);
            text.lines().next().unwrap_or_default().to_owned()
        }
        Run::Error(error) => explain(*error).into(),
    }
}

fn unit_states(
    out: &mut impl Write,
    units: &Result<Vec<Unit>, ReadError>,
    names: &mut Redactor,
) -> io::Result<()> {
    writeln!(out, "\nUnits")?;
    let units = match units {
        Ok(units) => units,
        Err(error) => return writeln!(out, "  Not read: {}", explain(*error)),
    };
    for unit in units {
        let get = |name: &str| unit.get(name).map_or("", String::as_str);
        let mut state = vec![get("LoadState"), get("ActiveState"), get("SubState")];
        state.push(get("UnitFileState"));
        state.retain(|word| !word.is_empty());
        let mut state = state.join(" ");
        if !matches!(get("Result"), "" | "success") || !matches!(get("ExecMainStatus"), "" | "0") {
            state += &format!(", ended with {} {}", get("Result"), get("ExecMainStatus"));
        }
        if !matches!(get("NRestarts"), "" | "0") {
            state += &format!(", restarted {} times", get("NRestarts"));
        }
        let changes = get("DropInPaths").split_whitespace().count() as u64;
        if changes > 0 {
            state += &format!(", {}", plural(changes, "drop-in"));
        }
        writeln!(out, "  {:<26} {}", clean(get("Id")), names.text(&state))?;
    }
    Ok(())
}

fn settings(
    out: &mut impl Write,
    settings: &Result<String, io::ErrorKind>,
    names: &mut Redactor,
) -> io::Result<()> {
    writeln!(out, "\nOptions in {SETTINGS}")?;
    let text = match settings {
        Ok(text) => text,
        Err(io::ErrorKind::NotFound) => {
            return writeln!(out, "  No such file. Zino is not installed as a service.");
        }
        Err(error) => return writeln!(out, "  Not read: {error}"),
    };
    for name in ["SERVE_OPTIONS", "HELPER_OPTIONS"] {
        let shown = match setting(text, name) {
            Some("") => "none".into(),
            Some(value) => options(value, names),
            None => "not set".into(),
        };
        writeln!(out, "  {name:<15} {}", clean(&shown))?;
    }
    Ok(())
}

fn pools(out: &mut impl Write, found: &Discovery, names: &mut Redactor) -> io::Result<()> {
    writeln!(out, "\nPools")?;
    let pools = match &found.pools {
        Ok(pools) if pools.is_empty() => return writeln!(out, "  None imported."),
        Ok(pools) => pools,
        Err(error) => return writeln!(out, "  Not read: {}", explain(*error)),
    };
    for pool in pools {
        writeln!(
            out,
            "  {}  {}, {} of {} allocated",
            names.name(Kind::Pool, &pool.name),
            clean(&pool.health),
            iec(pool.allocated_bytes),
            iec(pool.size_bytes)
        )?;
        if let Some(features) = found.features.iter().find_map(|all| all.get(&pool.guid)) {
            let off = features.flags.values().filter(|state| *state == "disabled");
            writeln!(
                out,
                "    readonly {}, compatibility {}, {} disabled",
                clean(features.readonly.as_deref().unwrap_or("unknown")),
                match features.compatibility.as_deref() {
                    Some(value @ ("off" | "legacy")) => value,
                    Some(_) => "set",
                    None => "unknown",
                },
                plural(off.count() as u64, "feature")
            )?;
        }
        match &found.status {
            Ok(status) => match (status.pools.get(&pool.name), status.errors.get(&pool.name)) {
                (Some(root), _) => {
                    for vdev in root.vdevs.values() {
                        device(out, vdev, 2, names)?;
                    }
                }
                (None, Some(error)) => writeln!(out, "    Not read: {}", explain(*error))?,
                (None, None) => writeln!(out, "    Without a topology.")?,
            },
            Err(error) => writeln!(out, "    Not read: {}", explain(*error))?,
        }
    }
    Ok(())
}

/// One device with its errors, then those below it.
fn device(out: &mut impl Write, vdev: &Vdev, depth: usize, names: &mut Redactor) -> io::Result<()> {
    let name = match vdev.vdevs.is_empty() {
        true => names.name(Kind::Disk, &vdev.name),
        // Such as `mirror-0`.
        false => clean(&vdev.name),
    };
    let counts = [&vdev.read_errors, &vdev.write_errors, &vdev.checksum_errors];
    let counts = counts.map(|count| count.as_deref().unwrap_or("?"));
    let class = match vdev.class.as_str() {
        "" | "normal" => "",
        class => class,
    };
    let line = format!(
        "{:indent$}{name}  {} {}  {} {class}",
        "",
        vdev.vdev_type,
        vdev.state,
        counts.join("/"),
        indent = depth * 2,
    );
    writeln!(out, "{}", clean(line.trim_end()))?;
    for child in vdev.vdevs.values() {
        device(out, child, depth + 1, names)?;
    }
    Ok(())
}

fn datasets(out: &mut impl Write, host: &Host, names: &mut Redactor) -> io::Result<()> {
    writeln!(out, "\nDatasets")?;
    let datasets = match &host.found.datasets {
        Ok(datasets) => datasets,
        Err(error) => return writeln!(out, "  Not read: {}", explain(*error)),
    };
    if datasets.is_empty() {
        writeln!(out, "  None.")?;
    }
    for (pool, snapshots) in &host.snapshots {
        let own = |name: &str| name.split('/').next() == Some(pool);
        let (mut filesystems, mut volumes, mut unmounted) = (0, 0, 0);
        for (_, dataset) in datasets.iter().filter(|(name, _)| own(name)) {
            match &dataset.kind {
                DatasetKind::Volume { .. } => volumes += 1,
                DatasetKind::Filesystem { mounted, .. } => {
                    filesystems += 1;
                    unmounted += u64::from(!mounted);
                }
            }
        }
        let locked = host.found.properties.iter().flatten();
        let locked = locked.filter(|(name, properties)| own(name) && !properties.unlocked());
        let snapshots = match snapshots {
            Ok(count) => plural(*count as u64, "snapshot"),
            Err(error) => format!("snapshots not read: {}", explain(*error)),
        };
        writeln!(
            out,
            "  {}  {}, {unmounted} not mounted, {}, {} locked, {snapshots}",
            names.name(Kind::Pool, pool),
            plural(filesystems, "filesystem"),
            plural(volumes, "volume"),
            locked.count()
        )?;
    }
    if let Err(error) = &host.found.properties {
        writeln!(out, "  Properties not read: {}", explain(*error))?;
    }
    Ok(())
}

/// How many of each kind, because a share is mostly names.
fn shares(out: &mut impl Write, shares: &Shares) -> io::Result<()> {
    writeln!(out, "\nShares")?;
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    for share in &shares.shares {
        let protocol = match share.protocol {
            Protocol::Smb => "SMB",
            Protocol::Nfs => "NFS",
        };
        let origin = match share.origin {
            Origin::Managed => "by Zino",
            Origin::Edited => "by Zino, changed by hand",
            Origin::OpenZfs => "by a ZFS property",
            Origin::External => "from other files",
            Origin::Conflict => "defined twice",
        };
        let state = match share.state {
            State::Active => "active",
            State::Inactive => "not active",
            State::Unsaved => "active until a restart",
            State::Unknown => "state unknown",
        };
        let mounted = match share.dataset {
            Some((_, false)) => ", not mounted",
            _ => "",
        };
        let kind = format!("{protocol} {origin}, {state}{mounted}");
        *kinds.entry(kind).or_default() += 1;
    }
    if kinds.is_empty() && shares.errors.is_empty() {
        writeln!(out, "  None.")?;
    }
    for (kind, count) in kinds {
        writeln!(out, "  {count} {kind}")?;
    }
    for (what, error) in &shares.errors {
        writeln!(out, "  Not read, {what}: {}", explain(*error))?;
    }
    Ok(())
}

/// The slowest first, which is what a page waits for.
fn readings(out: &mut impl Write, readings: &[Reading], names: &mut Redactor) -> io::Result<()> {
    const WIDTH: usize = 60;
    writeln!(out, "\nCommands")?;
    let mut sorted: Vec<_> = readings.iter().collect();
    sorted.sort_by_key(|reading| std::cmp::Reverse(reading.took));
    for reading in sorted {
        let program = reading.query.program();
        let program = program.rsplit('/').next().unwrap_or(program);
        let command = format!("{program} {}", reading.query.args().join(" "));
        let command = names.text(&command);
        let mut shown: String = command.chars().take(WIDTH).collect();
        if shown.len() < command.len() {
            shown.push('…');
        }
        let result = match &reading.result {
            Ok(bytes) => iec(*bytes as u64),
            Err(error) => explain(*error).into(),
        };
        let took = reading.took.as_millis();
        writeln!(out, "  {took:>6} ms  {shown}  {result}")?;
    }
    Ok(())
}
