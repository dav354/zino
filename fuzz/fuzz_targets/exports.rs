//! Exports that an operator wants, as JSON: two lists, the second replaces the first.
#![no_main]

use std::collections::BTreeMap;

use libfuzzer_sys::{Corpus, fuzz_target};
use zino_core::dataset::{Dataset, DatasetKind, Property, Source};
use zino_core::share::{Changes, Export, ExportPlan, Files, Reading, own_exports, write_exports};
use zino_fuzz::Exports;

fuzz_target!(|input: &[u8]| -> Corpus {
    let Ok(steps) = serde_json::from_slice::<[Vec<Export>; 2]>(input) else {
        return Corpus::Reject;
    };
    // A filesystem is mounted at every path.
    let paths = steps.iter().flatten().map(|export| export.path.as_str());
    let datasets: BTreeMap<_, _> = paths.enumerate().map(filesystem).collect();
    let plan = |files: &Files, changes: &Changes| {
        let reading = Reading {
            files,
            datasets: &datasets,
            native: &BTreeMap::new(),
        };
        ExportPlan::inspect(&reading, changes).ok()
    };
    let mut server = Exports::new(&[]);
    for wanted in steps {
        let former = server.files.clone();
        let mut changes: Changes = own_exports(former.exports.as_ref().unwrap())
            .expect("Zino wrote this file")
            .into_iter()
            .map(|export| (export.path, None))
            .collect();
        // One that is refused must not hide the others.
        let possible = wanted.into_iter().filter(|export| {
            let alone = Changes::from([(export.path.clone(), Some(export.clone().into()))]);
            plan(&Exports::new(&[]).files, &alone).is_some()
        });
        changes.extend(possible.map(|export| (export.path.clone(), Some(export.into()))));
        let Some(planned) = plan(&former, &changes) else {
            continue;
        };
        let again = plan(&former, &planned.changes());
        assert_eq!(again.as_ref(), Some(&planned), "the helper plans the same");

        server.replace(Some(write_exports(&planned.after)));
        let own = own_exports(server.files.exports.as_ref().unwrap());
        assert_eq!(own.as_ref(), Some(&planned.after), "{:?}", server.own());
        server.load();
        assert_eq!(
            planned.refused(&former, &server.files),
            Ok(Vec::new()),
            "{}",
            server.active()
        );
        assert!(planned.restored(&former, &former));
        // A plan can also change only what files of clients may do.
        let same = planned.before == planned.after;
        assert_eq!(planned.restored(&former, &server.files), same);
    }
    Corpus::Keep
});

fn filesystem((i, path): (usize, &str)) -> (String, Dataset) {
    let mountpoint = Property {
        value: path.into(),
        source: Source::Local,
    };
    let dataset = Dataset {
        guid: i as u64,
        used_bytes: 0,
        available_bytes: 0,
        referenced_bytes: 0,
        kind: DatasetKind::Filesystem {
            mounted: true,
            mountpoint,
        },
    };
    (format!("tank/{i}"), dataset)
}
