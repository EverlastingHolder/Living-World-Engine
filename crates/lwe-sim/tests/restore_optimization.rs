use lwe_sim::engine::Engine;
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use sha2::{Digest, Sha256};

fn valid_snapshot() -> String {
    let engine = Engine::new(load_old_crossing_v0().expect("fixture is valid"))
        .expect("fixture produces a valid engine");
    encode_snapshot(&engine).expect("snapshot encodes")
}

fn recalculate_event_prefix_hash(snapshot: &mut serde_json::Value) {
    let prefix = snapshot["event_log_prefix_utf8"]
        .as_str()
        .expect("snapshot contains event prefix");
    snapshot["event_log_prefix_sha256"] =
        serde_json::Value::String(format!("{:x}", Sha256::digest(prefix.as_bytes())));
}

#[test]
fn snapshot_rejects_duplicate_schema_version_even_when_values_match() {
    let encoded = valid_snapshot();
    let field = "\"schema_version\":\"lwe.snapshot.v3\",";
    assert_eq!(encoded.matches(field).count(), 1);
    let duplicate = encoded.replacen(
        field,
        "\"schema_version\":\"lwe.snapshot.v3\",\"schema_version\":\"lwe.snapshot.v3\",",
        1,
    );

    assert!(decode_snapshot(&duplicate).is_err());
}

#[test]
fn snapshot_rejects_conflicting_duplicate_schema_version() {
    let encoded = valid_snapshot();
    let field = "\"schema_version\":\"lwe.snapshot.v3\",";
    assert_eq!(encoded.matches(field).count(), 1);
    let duplicate = encoded.replacen(
        field,
        "\"schema_version\":\"lwe.snapshot.v2\",\"schema_version\":\"lwe.snapshot.v3\",",
        1,
    );

    assert!(decode_snapshot(&duplicate).is_err());
}

#[test]
fn snapshot_rejects_duplicate_nested_bootstrap_field() {
    let encoded = valid_snapshot();
    let field = "\"start_minute\":0,";
    assert_eq!(encoded.matches(field).count(), 1);
    let duplicate = encoded.replacen(field, "\"start_minute\":0,\"start_minute\":0,", 1);

    assert!(decode_snapshot(&duplicate).is_err());
}

#[test]
fn snapshot_accepts_schema_version_after_other_top_level_fields() {
    let encoded = valid_snapshot();
    let field = "\"schema_version\":\"lwe.snapshot.v3\",";
    assert_eq!(encoded.matches(field).count(), 1);
    let without_version = encoded.replacen(field, "", 1);
    let reordered = format!(
        "{},\"schema_version\":\"lwe.snapshot.v3\"}}",
        without_version.trim_end_matches('}')
    );

    assert!(decode_snapshot(&reordered).is_ok());
}

#[test]
fn unsupported_schema_version_wins_when_last_and_required_fields_are_missing() {
    let sparse = r#"{"unrecognized":true,"schema_version":"lwe.snapshot.v99"}"#;

    assert!(matches!(
        decode_snapshot(sparse),
        Err(lwe_sim::persistence::SnapshotError::UnsupportedSchemaVersion(version))
            if version == "lwe.snapshot.v99"
    ));
}

#[test]
fn snapshot_rejects_malformed_root_and_missing_version() {
    assert!(decode_snapshot("null").is_err());
    assert!(decode_snapshot("[]").is_err());
    assert!(decode_snapshot("{}").is_err());
}

#[test]
fn snapshot_rejects_crlf_event_prefix_with_matching_digest() {
    let encoded = valid_snapshot();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    value["event_log_prefix_utf8"] = serde_json::json!("{}\r\n");
    value["event_log_cursor"] = serde_json::json!(1);
    recalculate_event_prefix_hash(&mut value);

    assert!(decode_snapshot(&value.to_string()).is_err());
}

#[test]
fn snapshot_rejects_bom_event_prefix_with_matching_digest() {
    let encoded = valid_snapshot();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    value["event_log_prefix_utf8"] = serde_json::json!("\u{FEFF}{}\n");
    value["event_log_cursor"] = serde_json::json!(1);
    recalculate_event_prefix_hash(&mut value);

    assert!(decode_snapshot(&value.to_string()).is_err());
}

#[test]
fn snapshot_rejects_event_prefix_without_final_lf_with_matching_digest() {
    let encoded = valid_snapshot();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    value["event_log_prefix_utf8"] = serde_json::json!("{}");
    value["event_log_cursor"] = serde_json::json!(1);
    recalculate_event_prefix_hash(&mut value);

    assert!(decode_snapshot(&value.to_string()).is_err());
}

#[test]
fn snapshot_rejects_extra_blank_event_line_with_matching_digest() {
    let encoded = valid_snapshot();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    value["event_log_prefix_utf8"] = serde_json::json!("{}\n\n");
    value["event_log_cursor"] = serde_json::json!(2);
    recalculate_event_prefix_hash(&mut value);

    assert!(decode_snapshot(&value.to_string()).is_err());
}
