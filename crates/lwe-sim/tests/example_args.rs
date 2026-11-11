#[path = "../examples/support/args.rs"]
mod args;

use std::ffi::OsString;
use std::path::PathBuf;

use args::{CliError, CliOptions, parse_args, resolve_until};

fn argv(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn no_options_defaults_to_fixture_snapshot_time() {
    let options = parse_args([]).unwrap();

    assert_eq!(options, CliOptions::default());
    assert_eq!(options.until_minute, None);
}

#[test]
fn accepts_until_and_all_optional_file_paths() {
    let options = parse_args(argv(&[
        "--until",
        "300",
        "--inputs",
        "branch.jsonl",
        "--snapshot-in",
        "before.json",
        "--snapshot-out",
        "after.json",
        "--events-out",
        "events.jsonl",
    ]))
    .unwrap();

    assert_eq!(options.until_minute, Some(300));
    assert_eq!(options.inputs, Some(PathBuf::from("branch.jsonl")));
    assert_eq!(options.snapshot_in, Some(PathBuf::from("before.json")));
    assert_eq!(options.snapshot_out, Some(PathBuf::from("after.json")));
    assert_eq!(options.events_out, Some(PathBuf::from("events.jsonl")));
}

#[test]
fn help_is_a_valid_option() {
    assert!(parse_args(argv(&["--help"])).unwrap().help);
}

#[test]
fn rejects_invalid_time_and_malformed_options() {
    for input in ["", "-1", "1.5", "noon", "18446744073709551616"] {
        assert!(
            matches!(
                parse_args(argv(&["--until", input])),
                Err(CliError::InvalidUntil(_))
            ),
            "unexpected result for {input:?}"
        );
    }
    assert!(matches!(
        parse_args(argv(&["--mystery"])),
        Err(CliError::UnknownOption(_))
    ));
}

#[test]
fn rejects_missing_or_empty_values() {
    for option in [
        "--until",
        "--inputs",
        "--snapshot-in",
        "--snapshot-out",
        "--events-out",
    ] {
        assert!(
            matches!(parse_args(argv(&[option])), Err(CliError::MissingValue(_))),
            "{option} must require a value"
        );
    }
    for option in [
        "--inputs",
        "--snapshot-in",
        "--snapshot-out",
        "--events-out",
    ] {
        assert!(
            matches!(parse_args(argv(&[option, ""])), Err(CliError::EmptyPath(_))),
            "{option} must reject an empty path"
        );
    }
}

#[test]
fn rejects_duplicate_options_instead_of_silently_overriding_them() {
    for input in [
        argv(&["--until", "120", "--until", "300"]),
        argv(&["--inputs", "one.jsonl", "--inputs", "two.jsonl"]),
        argv(&["--snapshot-in", "one.json", "--snapshot-in", "two.json"]),
    ] {
        assert!(matches!(
            parse_args(input),
            Err(CliError::DuplicateOption(_))
        ));
    }
}

#[test]
fn default_target_never_moves_back_from_a_later_snapshot_or_trace_time() {
    assert_eq!(resolve_until(None, 0), Ok(120));
    assert_eq!(resolve_until(None, 300), Ok(300));
    assert_eq!(resolve_until(Some(4320), 300), Ok(4320));
    assert_eq!(
        resolve_until(Some(120), 300),
        Err(CliError::TargetBeforeCurrent {
            target_minute: 120,
            current_minute: 300,
        })
    );
}
