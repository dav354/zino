//! The file of the host and that of a person, separated by NUL, and one change of the latter.
#![no_main]

use libfuzzer_sys::fuzz_target;
use zino_core::config::{Change, File, KEYS, Setting, Settings, change};

fuzz_target!(|input: &str| {
    let (host, person) = input.split_once('\0').unwrap_or(("", input));
    let (host, before) = (File::read(host), File::read(person));
    Settings::merge(&host, &before);
    let theme = Setting::Theme("nord");
    let Ok(changed) = change(person, &Change::Set(theme.clone())) else {
        return;
    };
    let after = File::read(&changed);
    assert_eq!(after.get(theme.key()), Some(&theme));
    for key in KEYS.into_iter().filter(|key| *key != theme.key()) {
        assert_eq!(after.get(key), before.get(key));
    }
    let reset = change(&changed, &Change::Reset(theme.key())).unwrap();
    assert_eq!(File::read(&reset).get(theme.key()), None);
});
