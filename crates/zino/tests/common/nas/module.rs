//! The parameters of the ZFS module, from the report of a Debian guest. They can change.

use std::path::PathBuf;

use serde_json::Value as Json;

use super::super::module::{Module, OWN};
use super::documents::success;
use zino_core::parameter::{ModuleFiles, in_order};
use zino_core::query::Run;

fn report() -> Json {
    serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/debian-13/openzfs-2.3.9/parameters.json"
    ))
    .unwrap()
}

fn text(value: &Json) -> String {
    value.as_str().unwrap().to_owned()
}

/// What one probe of the report printed.
pub fn output(probe: &str) -> String {
    let report = report();
    let probes = report["probes"].as_array().unwrap();
    text(&probes.iter().find(|p| p["name"] == probe).unwrap()["stdout"])
}

pub fn module() -> Module {
    let report = report();
    let values = report["parameters"].as_array().unwrap().iter();
    let values: Vec<_> = values
        .map(|value| {
            let mode = u32::from_str_radix(value["mode"].as_str().unwrap(), 8).unwrap();
            let part = |key: &str| value[key].as_str().unwrap().trim();
            (part("name"), part("value"), mode)
        })
        .collect();
    let mut module = Module::new(&values);
    let limit = |name: &str| {
        let text = output("limits");
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("{name} ")));
        line.unwrap().rsplit(' ').next().unwrap().parse().unwrap()
    };
    module.limits = [limit("c_min"), limit("c_max"), 6 << 30];
    module.refused = vec![("zio_taskq_read", "nonsense")];
    module
}

/// The files of the guest, with Zino's own among them.
pub fn files(module: &Module) -> ModuleFiles {
    let report = report();
    let files = report["files"].as_array().unwrap();
    let mut files: Vec<_> = files
        .iter()
        .map(|file| (PathBuf::from(text(&file["path"])), text(&file["text"])))
        .collect();
    for (path, text) in module.sorted() {
        files.push((path.into(), text));
    }
    let paths = files.iter().map(|(path, _)| path.clone());
    let configuration = in_order(paths).into_iter().map(|path| {
        let (_, text) = files.iter().find(|(found, _)| *found == path).unwrap();
        (path.to_str().unwrap().to_owned(), text.clone())
    });
    ModuleFiles {
        values: Ok(module.values()),
        configuration: Ok(configuration.collect()),
        command_line: Ok(text(&report["cmdline"])),
        ..module.files()
    }
}

/// `modprobe` reads the files in the order of their names, so Zino's lines come last.
pub fn options(module: &Module) -> Run {
    let own = std::fs::read_to_string(module.configuration(OWN)).unwrap_or_default();
    let own = own
        .lines()
        .filter_map(|line| line.strip_prefix("options zfs "));
    let own = own.collect::<Vec<_>>().join(" ");
    success(format!("{} {own}\n", output("effective").trim_end()).into())
}
