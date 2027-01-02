//! A support report: known names by line, the options of the helper and lines of the log, each
//! behind a zero byte.
#![no_main]

use libfuzzer_sys::{Corpus, fuzz_target};
use zino_core::format::misleading;
use zino_core::redact::{Kind, Redactor};
use zino_core::support::{journal, options, setting, units};
use zino_fuzz::success;

fuzz_target!(|input: &[u8]| -> Corpus {
    let _ = units(success(input));
    let _ = journal(success(input));
    let Ok(text) = std::str::from_utf8(input) else {
        return Corpus::Reject;
    };
    let mut parts = text.splitn(3, '\0');
    let (Some(known), Some(arguments), Some(log)) = (parts.next(), parts.next(), parts.next())
    else {
        return Corpus::Reject;
    };
    let mut names = Redactor::new(false);
    for name in known.lines() {
        names.dataset(name);
    }
    let _ = setting(arguments, "HELPER_OPTIONS");
    let mut shown = vec![options(arguments, &mut names)];
    shown.extend(log.lines().map(|line| names.text(line)));
    assert!(
        !shown.iter().any(|line| line.contains(misleading)),
        "{shown:?}"
    );

    // A name that stands alone is always replaced, whatever came before it.
    for name in known.lines().filter(|name| !name.is_empty()) {
        let first = names.name(Kind::Id, name);
        assert_eq!(first, names.name(Kind::Pool, name), "one placeholder");
        let kept = ["nobody", "root", "zfs", "zino", "zpool"].contains(&name);
        assert!(kept || first != name, "{name:?} stays");
    }
    Corpus::Keep
});
