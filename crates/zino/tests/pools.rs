use serde_json::{Value, json};
use zino_core::PoolSummary;
use zino_core::zpool::{Capture, ReadError, parse_pools};

const LIST: &[u8] =
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/healthy-list.json");
const STATUS: &[u8] =
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/healthy-status.json");
const BLANK: &[u8] =
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/empty-list.stdout");
const EMPTY: &[u8] =
    include_bytes!("../../../tests/fixtures/debian-13/openzfs-2.3.9/empty-status.json");

fn ok(stdout: &[u8]) -> Capture<'_> {
    Capture::Success {
        stdout,
        stderr: b"",
    }
}

fn changed(path: &str, value: Value) -> Vec<u8> {
    let mut list: Value = serde_json::from_slice(LIST).unwrap();
    *list.pointer_mut(path).unwrap() = value;
    serde_json::to_vec(&list).unwrap()
}

#[test]
fn actual_pool_summary_needs_no_status() {
    for status in [
        None,
        Some(Capture::Error(ReadError::CommandFailed)),
        Some(ok(STATUS)),
    ] {
        assert_eq!(
            parse_pools(ok(LIST), status).unwrap(),
            [PoolSummary {
                name: "tank".into(),
                guid: 2782408555610479018,
                health: "ONLINE".into(),
                size_bytes: 1006632960,
                allocated_bytes: 125952,
                free_bytes: 1006507008,
            }]
        );
    }
}

#[test]
fn blank_listing_needs_a_confirmed_empty_guest() {
    assert!(parse_pools(ok(BLANK), Some(ok(EMPTY))).unwrap().is_empty());
    for status in [
        None,
        Some(ok(STATUS)),
        Some(ok(BLANK)),
        Some(ok(LIST)),
        Some(ok(b"{}")),
    ] {
        assert!(parse_pools(ok(BLANK), status).is_err());
    }
    let warning = Capture::Success {
        stdout: BLANK,
        stderr: b"unexpected diagnostic",
    };
    assert_eq!(
        parse_pools(warning, Some(ok(EMPTY))),
        Err(ReadError::UnconfirmedEmpty)
    );
}

#[test]
fn failed_observations_never_signal_empty_inventory() {
    for error in [
        ReadError::CommandFailed,
        ReadError::TimedOut,
        ReadError::Truncated,
        ReadError::Denied,
    ] {
        assert_eq!(
            parse_pools(Capture::Error(error), Some(ok(EMPTY))),
            Err(error)
        );
        assert_eq!(
            parse_pools(ok(BLANK), Some(Capture::Error(error))),
            Err(error)
        );
    }
}

#[test]
fn invalid_documents_are_not_empty_or_echoed() {
    for bytes in [
        b"  \n".as_slice(),
        b"{bad input",
        b"{}",
        &LIST[..LIST.len() - 10],
        EMPTY,
    ] {
        assert_eq!(
            parse_pools(ok(bytes), Some(ok(EMPTY))),
            Err(ReadError::InvalidOutput)
        );
    }
    for field in ["vers_major", "vers_minor"] {
        let bytes = changed(&format!("/output_version/{field}"), json!(2));
        assert_eq!(
            parse_pools(ok(&bytes), None),
            Err(ReadError::UnsupportedVersion)
        );
    }
}

#[test]
fn only_objects_can_confirm_an_empty_inventory() {
    for status in [
        br#"[["zpool status",0,1],{}]"#.as_slice(),
        br#"{"output_version":["zpool status",0,1],"pools":{}}"#,
        br#"{"output_version":{"command":"zpool status","vers_major":0,"vers_minor":1},"pools":[]}"#,
    ] {
        assert_eq!(parse_pools(ok(BLANK), Some(ok(status))), Err(ReadError::InvalidOutput));
    }
}

#[test]
fn duplicate_pool_keys_do_not_silently_replace_an_observation() {
    let list: Value = serde_json::from_slice(LIST).unwrap();
    let pool = &list["pools"]["tank"];
    let version = &list["output_version"];
    let duplicate =
        format!(r#"{{"output_version":{version},"pools":{{"tank":{pool},"tank":{pool}}}}}"#);
    assert_eq!(
        parse_pools(ok(duplicate.as_bytes()), None),
        Err(ReadError::InvalidOutput)
    );
}

#[test]
fn missing_and_invalid_properties_never_become_zero() {
    for value in [
        json!(null),
        json!(1),
        json!(""),
        json!("960M"),
        json!("-1"),
        json!("+1"),
        json!("18446744073709551616"),
    ] {
        let bytes = changed("/pools/tank/properties/size/value", value);
        assert_eq!(parse_pools(ok(&bytes), None), Err(ReadError::InvalidOutput));
    }
    for field in ["size", "free", "allocated", "health", "guid"] {
        let mut list: Value = serde_json::from_slice(LIST).unwrap();
        list["pools"]["tank"]["properties"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert_eq!(
            parse_pools(ok(&serde_json::to_vec(&list).unwrap()), None),
            Err(ReadError::InvalidOutput)
        );
    }
}

#[test]
fn conflicting_names_or_guids_are_rejected() {
    for (path, value) in [
        ("/pools/tank/name", "other"),
        ("/pools/tank/pool_guid", "42"),
    ] {
        let bytes = changed(path, json!(value));
        assert_eq!(
            parse_pools(ok(&bytes), None),
            Err(ReadError::InconsistentIdentity)
        );
    }
    let mut list: Value = serde_json::from_slice(LIST).unwrap();
    list["pools"]["other"] = list["pools"]["tank"].clone();
    list["pools"]["other"]["name"] = json!("other");
    assert_eq!(
        parse_pools(ok(&serde_json::to_vec(&list).unwrap()), None),
        Err(ReadError::InconsistentIdentity)
    );
}

#[test]
fn unknown_health_and_large_values_are_preserved() {
    let bytes = changed("/pools/tank/properties/health/value", json!("NEW_STATE"));
    assert_eq!(
        parse_pools(ok(&bytes), None).unwrap()[0].health,
        "NEW_STATE"
    );
    let bytes = changed(
        "/pools/tank/properties/free/value",
        json!(u64::MAX.to_string()),
    );
    assert_eq!(
        parse_pools(ok(&bytes), None).unwrap()[0].free_bytes,
        u64::MAX
    );
}
