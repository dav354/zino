//! Module parameters as the guests of three systems report them.

use std::path::PathBuf;

use futures_util::FutureExt;
use serde_json::Value as Json;

use zino_core::parameter::{
    Limits, Module, ModuleFiles, Parameter, Source, Value, in_order, observe,
};
use zino_core::query::{Query, Run, Runner};

struct Guest(Json);

fn text(value: &Json) -> String {
    value.as_str().unwrap().to_owned()
}

impl Guest {
    fn output(&self, probe: &str) -> String {
        let probes = self.0["probes"].as_array().unwrap();
        text(&probes.iter().find(|p| p["name"] == probe).unwrap()["stdout"])
    }
}

impl Runner for Guest {
    async fn run(&self, query: Query) -> Run {
        let probe = match query {
            Query::ParameterMeanings => "meaning",
            Query::ParameterOptions => "effective",
            _ => panic!("{query:?}"),
        };
        Run::Success {
            stdout: self.output(probe).into(),
            stderr: Vec::new(),
        }
    }

    async fn module_files(&self) -> ModuleFiles {
        let values = self.0["parameters"].as_array().unwrap().iter();
        let values = values.map(|value| Value {
            name: text(&value["name"]),
            text: Some(text(&value["value"])),
            changeable: value["mode"] == "644",
        });
        let files = self.0["files"].as_array().unwrap();
        let paths = files.iter().map(|file| PathBuf::from(text(&file["path"])));
        let configuration = in_order(paths).into_iter().map(|path| {
            let path = path.to_str().unwrap();
            let file = files.iter().find(|file| file["path"] == path).unwrap();
            (path.to_owned(), text(&file["text"]))
        });
        ModuleFiles {
            values: Ok(values.collect()),
            configuration: Ok(configuration.collect()),
            command_line: Ok(text(&self.0["cmdline"])),
            arc: Ok(self.output("limits")),
            mounts: Ok(String::new()),
        }
    }
}

fn parameter<'a>(module: &'a Module, name: &str) -> &'a Parameter {
    let all = module.parameters.as_ref().unwrap();
    all.iter().find(|parameter| parameter.name == name).unwrap()
}

#[test]
fn three_systems_tell_every_parameter_and_what_sets_it() {
    for (report, count, fixed, max) in [
        (
            include_str!("../../../tests/fixtures/debian-13/openzfs-2.3.9/parameters.json"),
            362,
            15,
            3_038_003_200,
        ),
        (
            include_str!("../../../tests/fixtures/ubuntu-26.04/openzfs-2.4.1/parameters.json"),
            368,
            12,
            3_026_153_472,
        ),
        (
            include_str!("../../../tests/fixtures/proxmox-9.3/openzfs-2.4.4/parameters.json"),
            368,
            12,
            3_029_807_104,
        ),
    ] {
        let guest = Guest(serde_json::from_str(report).unwrap());
        let module = observe(&guest).now_or_never().unwrap();
        assert_eq!((module.meanings, module.saved), (None, None));
        let limits: Limits = module.limits.unwrap();
        assert_eq!(limits.max, max);
        let all = module.parameters.as_ref().unwrap();
        assert_eq!(all.len(), count);
        assert_eq!(all.iter().filter(|p| !p.changeable).count(), fixed);
        assert!(
            all.iter()
                .all(|p| p.running.is_some() && p.meaning.is_some())
        );

        let saved = |name: &str| {
            let saved = parameter(&module, name).saved.clone().unwrap();
            let Some(Source::File(path)) = saved.source else {
                panic!("{name}: {saved:?}")
            };
            (saved.value, path)
        };
        let place = |value: &str, file: &str| (value.into(), format!("/etc/modprobe.d/{file}"));
        // zfs-more.conf comes before zfs.conf.
        assert_eq!(saved("zfs_txg_timeout"), place("10", "zfs.conf"));
        let words = "fixed,1,6 null scale null";
        assert_eq!(saved("zio_taskq_read"), place(words, "zfs-more.conf"));
        let words = "batch,30,3 null scale null";
        assert_eq!(saved("zio_taskq_write"), place(words, "zfs-most.conf"));
        assert_eq!(saved("zfs_prefetch_disable"), place("1", "zfs-most.conf"));
        // Only a hidden file and one with another ending set it.
        assert_eq!(parameter(&module, "spa_slop_shift").saved, None);
        assert_eq!(all.iter().filter(|p| p.saved.is_some()).count(), 5);
        assert_eq!(all.iter().filter(|p| p.pending().is_some()).count(), 5);

        let raidz = parameter(&module, "zfs_vdev_raidz_impl");
        assert_eq!(raidz.current(), Some("fastest"));
        assert_eq!(raidz.others()[..2], ["cycle", "original"]);
    }
}
