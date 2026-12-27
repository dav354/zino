//! The parameters of the ZFS module, from the report of a Debian guest.

use std::path::PathBuf;

use serde_json::Value as Json;

use zino_core::parameter::{ModuleFiles, Value, in_order};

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

pub fn files() -> ModuleFiles {
    let report = report();
    let values = report["parameters"].as_array().unwrap().iter();
    let values = values.map(|value| Value {
        name: text(&value["name"]),
        text: Some(text(&value["value"])),
        changeable: value["mode"] == "644",
    });
    let files = report["files"].as_array().unwrap();
    let paths = files.iter().map(|file| PathBuf::from(text(&file["path"])));
    let configuration = in_order(paths).into_iter().map(|path| {
        let path = path.to_str().unwrap();
        let file = files.iter().find(|file| file["path"] == path).unwrap();
        (path.to_owned(), text(&file["text"]))
    });
    ModuleFiles {
        values: Ok(values.collect()),
        configuration: Ok(configuration.collect()),
        command_line: Ok(text(&report["cmdline"])),
        arc: Ok(output("limits")),
    }
}
