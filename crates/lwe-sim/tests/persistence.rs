use lwe_sim::engine::{Engine, InputTraceRecord};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{ActorId, RequestId, RouteId};
use lwe_sim::persistence::{
    decode_inputs_jsonl, decode_snapshot, encode_events_jsonl, encode_inputs_jsonl, encode_snapshot,
};
use lwe_sim::runtime::SimMinute;
use sha2::{Digest, Sha256};

fn engine_in_transit() -> Engine {
    let mut engine = Engine::new(load_old_crossing_v0().expect("fixture is valid"))
        .expect("fixture produces a valid engine");
    engine
        .submit(lwe_sim::model::ProposedInteraction::begin_travel(
            RequestId::new("PERSIST_TRAVEL"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .expect("travel proposal has a result");
    engine
        .advance_to(SimMinute::new(10))
        .expect("forward advance succeeds");
    engine
}

fn recalculate_event_prefix_hash(snapshot: &mut serde_json::Value) {
    let prefix = snapshot["event_log_prefix_utf8"]
        .as_str()
        .expect("snapshot contains event prefix");
    snapshot["event_log_prefix_sha256"] =
        serde_json::Value::String(format!("{:x}", Sha256::digest(prefix.as_bytes())));
}

#[test]
fn snapshot_round_trip_preserves_transit_events_diagnostics_and_interleaved_input_trace() {
    let engine = engine_in_transit();
    let encoded = encode_snapshot(&engine).expect("engine snapshot encodes");
    let restored = decode_snapshot(&encoded).expect("snapshot restores");

    assert_eq!(restored.world(), engine.world());
    assert_eq!(restored.now(), engine.now());
    assert_eq!(restored.events(), engine.events());
    assert_eq!(restored.diagnostics(), engine.diagnostics());
    assert_eq!(restored.input_trace(), engine.input_trace());
    assert_eq!(
        encode_events_jsonl(&restored).unwrap(),
        encode_events_jsonl(&engine).unwrap()
    );
    assert_eq!(
        encode_inputs_jsonl(&restored).unwrap(),
        encode_inputs_jsonl(&engine).unwrap()
    );
    assert_eq!(encode_snapshot(&restored).unwrap(), encoded);
}

#[test]
fn input_trace_jsonl_preserves_submit_and_advance_order_and_reports_line_errors() {
    let trace =
        "{\"kind\":\"advance_to\",\"payload\":5}\n{\"kind\":\"advance_to\",\"payload\":3}\n";
    let decoded = decode_inputs_jsonl(trace).expect("well-formed lines decode");

    assert_eq!(
        decoded,
        vec![
            InputTraceRecord::AdvanceTo(SimMinute::new(5)),
            InputTraceRecord::AdvanceTo(SimMinute::new(3)),
        ]
    );
    let error = decode_inputs_jsonl("{\"kind\":\"advance_to\",\"payload\":5}\nnot-json\n")
        .expect_err("malformed second record fails");
    assert_eq!(error.line(), Some(2));
}

#[test]
fn snapshot_restore_rejects_wrong_event_hash_cursor_schema_and_unknown_fields() {
    let encoded = encode_snapshot(&engine_in_transit()).unwrap();

    let mut wrong_hash: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    wrong_hash["event_log_prefix_sha256"] = serde_json::json!("00");
    assert!(decode_snapshot(&wrong_hash.to_string()).is_err());

    let mut wrong_cursor: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    wrong_cursor["event_log_cursor"] = serde_json::json!(99);
    assert!(decode_snapshot(&wrong_cursor.to_string()).is_err());

    let mut unknown_schema: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    unknown_schema["schema_version"] = serde_json::json!("future.snapshot.v99");
    assert!(decode_snapshot(&unknown_schema.to_string()).is_err());

    let mut unknown_field: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    unknown_field["unrecognized_state"] = serde_json::json!(true);
    assert!(decode_snapshot(&unknown_field.to_string()).is_err());
}

#[test]
fn snapshot_restore_rejects_truncated_event_prefix_even_when_digest_matches() {
    let encoded = encode_snapshot(&engine_in_transit()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    value["event_log_prefix_utf8"] = serde_json::json!("{\"incomplete\":true}");
    recalculate_event_prefix_hash(&mut value);

    assert!(decode_snapshot(&value.to_string()).is_err());
}

#[test]
fn snapshot_restore_rejects_noncanonical_event_whitespace_even_when_digest_matches() {
    let encoded = encode_snapshot(&engine_in_transit()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    let prefix = value["event_log_prefix_utf8"].as_str().unwrap();
    value["event_log_prefix_utf8"] = serde_json::json!(format!("{} \n", prefix.trim_end()));
    recalculate_event_prefix_hash(&mut value);

    assert!(decode_snapshot(&value.to_string()).is_err());
}

#[test]
fn snapshot_restore_rejects_unsupported_stock_holder_even_when_event_digest_matches() {
    let encoded = encode_snapshot(&engine_in_transit()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    value["world_facts"]["stock_lots"]["LOT_N1_WOOD"]["holder_id"] =
        serde_json::json!("NO_SUCH_ACTOR");
    recalculate_event_prefix_hash(&mut value);

    assert!(decode_snapshot(&value.to_string()).is_err());
}
