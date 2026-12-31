use lwe_sim::bootstrap::{
    AgentPrivateState, BootstrapMetadata, ScenarioMetadata, WorldBootstrap, WorldConfig,
};
use lwe_sim::engine::{Engine, EventId, InputTraceRecord, WorldEventKind};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{ActorId, RequestId, RouteId, WorldState};
use lwe_sim::persistence::{
    SnapshotError, decode_inputs_jsonl, decode_snapshot, encode_events_jsonl, encode_inputs_jsonl,
    encode_snapshot,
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

fn engine_without_scenario_metadata() -> Engine {
    let world = WorldState::from_parts(vec![], vec![], vec![], vec![], vec![])
        .expect("empty world is structurally valid");
    let bootstrap = WorldBootstrap {
        world,
        config: WorldConfig {
            start_minute: SimMinute::new(0),
            baseline_law_mode: "baseline_v0".to_owned(),
            rng_algorithm_id: "splitmix64_v1".to_owned(),
            rng_state_hex: "0000000000000001".to_owned(),
            rng_draw_count: 0,
        },
        metadata: BootstrapMetadata {
            initial_agent_private_state: AgentPrivateState::default(),
            scenario_metadata: None,
        },
    };
    Engine::from_bootstrap(bootstrap).expect("generic bootstrap produces an engine")
}

#[test]
fn unknown_scenario_metadata_payload_is_preserved_opaquely() {
    let world = WorldState::from_parts(vec![], vec![], vec![], vec![], vec![])
        .expect("empty world is structurally valid");
    let scenario_metadata = ScenarioMetadata {
        scenario_id: "third_party_world".to_owned(),
        schema_version: "vendor.schema.v9".to_owned(),
        version: "9.2.1".to_owned(),
        payload: serde_json::json!({
            "custom_rules": {"phase": "night", "temperature": [4, 8, 12]},
            "opaque_future_field": {"nested": true}
        }),
    };
    let bootstrap = WorldBootstrap {
        world,
        config: WorldConfig {
            start_minute: SimMinute::new(7),
            baseline_law_mode: "baseline_v0".to_owned(),
            rng_algorithm_id: "splitmix64_v1".to_owned(),
            rng_state_hex: "0000000000000001".to_owned(),
            rng_draw_count: 0,
        },
        metadata: BootstrapMetadata {
            initial_agent_private_state: AgentPrivateState::default(),
            scenario_metadata: Some(scenario_metadata.clone()),
        },
    };
    let engine = Engine::from_bootstrap(bootstrap).expect("generic scenario metadata is opaque");
    let encoded = encode_snapshot(&engine).expect("snapshot encodes");
    let restored = decode_snapshot(&encoded).expect("unknown scenario snapshot restores");
    let round_tripped: serde_json::Value =
        serde_json::from_str(&encode_snapshot(&restored).unwrap()).unwrap();

    assert_eq!(
        serde_json::from_value::<ScenarioMetadata>(
            round_tripped["bootstrap"]["metadata"]["scenario_metadata"].clone()
        )
        .unwrap(),
        scenario_metadata
    );
}

#[test]
fn snapshot_round_trip_preserves_transit_events_diagnostics_and_interleaved_input_trace() {
    let engine = engine_in_transit();
    let encoded = encode_snapshot(&engine).expect("engine snapshot encodes");
    let value: serde_json::Value = serde_json::from_str(&encoded).expect("snapshot is JSON");
    assert_eq!(value["schema_version"], "lwe.snapshot.v4");
    assert_eq!(value["engine_ruleset_version"], "lwe-m2-rules-v4");
    assert!(value["scheduled_queue"].is_array());
    assert!(value.get("scheduled").is_none());
    assert_eq!(
        value["scheduled_queue"][0]["payload"]["payload"]["start_event_id"],
        0
    );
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
fn pending_arrival_uses_explicit_start_event_id_when_reserved_id_has_a_gap() {
    let mut value: serde_json::Value =
        serde_json::from_str(&encode_snapshot(&engine_in_transit()).unwrap()).unwrap();
    let arrival_task = &mut value["scheduled_queue"][0]["payload"]["payload"];
    assert_eq!(arrival_task["start_event_id"], 0);
    arrival_task["arrival_event_id"] = serde_json::json!(5);
    value["next_event_sequence"] = serde_json::json!(6);

    let mut engine = decode_snapshot(&value.to_string())
        .expect("snapshot with a valid reserved-ID gap restores");
    engine
        .advance_to(SimMinute::new(300))
        .expect("the scheduled arrival completes");
    let arrival = engine
        .events()
        .iter()
        .find(|event| matches!(&event.kind, WorldEventKind::TravelArrived { .. }))
        .expect("arrival event is recorded");
    assert_eq!(arrival.id, EventId::new(5));
    assert_eq!(arrival.parent_event_ids, vec![EventId::new(0)]);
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
fn snapshot_restore_rejects_previous_schema_and_ruleset_at_the_version_boundary() {
    let encoded = encode_snapshot(&engine_in_transit()).expect("current snapshot encodes");
    let current: serde_json::Value = serde_json::from_str(&encoded).expect("snapshot is JSON");

    let mut previous_schema = current.clone();
    previous_schema["schema_version"] = serde_json::json!("lwe.snapshot.v3");
    previous_schema["engine_ruleset_version"] = serde_json::json!("lwe-m1-rules-v3");
    assert!(matches!(
        decode_snapshot(&previous_schema.to_string()),
        Err(SnapshotError::UnsupportedSchemaVersion(version)) if version == "lwe.snapshot.v3"
    ));

    let mut previous_rules = current;
    previous_rules["engine_ruleset_version"] = serde_json::json!("lwe-m1-rules-v3");
    assert!(matches!(
        decode_snapshot(&previous_rules.to_string()),
        Err(SnapshotError::UnsupportedRulesetVersion(version)) if version == "lwe-m1-rules-v3"
    ));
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

#[test]
fn scenario_neutral_bootstrap_without_scenario_metadata_round_trips() {
    let engine = engine_without_scenario_metadata();
    let encoded = encode_snapshot(&engine).expect("generic snapshot encodes");
    let value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    assert!(value["bootstrap"]["metadata"]["scenario_metadata"].is_null());

    let restored = decode_snapshot(&encoded).expect("scenario-neutral snapshot restores");
    assert_eq!(restored.world(), engine.world());
    assert_eq!(restored.now(), engine.now());
    assert_eq!(
        encode_snapshot(&restored).unwrap(),
        encoded,
        "generic bootstrap is preserved without scenario-specific fields"
    );
}

#[test]
fn current_agent_private_state_is_distinct_from_immutable_initial_payload() {
    let encoded = encode_snapshot(&Engine::new(load_old_crossing_v0().unwrap()).unwrap()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    let initial = value["bootstrap"]["metadata"]["initial_agent_private_state"].clone();
    let current = serde_json::json!({
        "agents": {
            "N1": {"opaque_extension": {"belief_revision": 7}},
            "N2": {"opaque_extension": {"belief_revision": 3}}
        }
    });
    assert_ne!(current, initial);
    value["agent_private_state"] = current.clone();

    let restored = decode_snapshot(&value.to_string())
        .expect("current opaque state may evolve independently of fixture initial data");
    assert_eq!(
        restored.agent_private_state().agents[&ActorId::new("N1")],
        current["agents"]["N1"]
    );
    let round_tripped: serde_json::Value =
        serde_json::from_str(&encode_snapshot(&restored).unwrap()).unwrap();
    assert_eq!(
        round_tripped["bootstrap"]["metadata"]["initial_agent_private_state"], initial,
        "immutable fixture initialization is retained separately"
    );
    assert_eq!(round_tripped["agent_private_state"], current);
}

#[test]
fn snapshot_v1_is_rejected_with_an_explicit_schema_version_error() {
    let encoded = encode_snapshot(&engine_without_scenario_metadata()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    value["schema_version"] = serde_json::json!("lwe.snapshot.v1");

    match decode_snapshot(&value.to_string()) {
        Err(error) => assert!(
            error
                .to_string()
                .contains("unsupported snapshot schema version")
        ),
        Ok(_) => panic!("snapshot v1 must be rejected explicitly"),
    }
}

#[test]
fn snapshot_v2_is_rejected_without_implicit_migration() {
    let mut value: serde_json::Value =
        serde_json::from_str(&encode_snapshot(&engine_in_transit()).unwrap()).unwrap();
    value["schema_version"] = serde_json::json!("lwe.snapshot.v2");
    value["engine_ruleset_version"] = serde_json::json!("lwe-m1-rules-v2");
    value["scheduled_queue"][0]["payload"]["payload"]
        .as_object_mut()
        .unwrap()
        .remove("start_event_id");
    assert!(matches!(
        decode_snapshot(&value.to_string()),
        Err(lwe_sim::persistence::SnapshotError::UnsupportedSchemaVersion(version))
            if version == "lwe.snapshot.v2"
    ));
}

#[test]
fn legacy_snapshot_v1_shape_is_rejected_before_v2_fields_are_required() {
    let legacy_shape = serde_json::json!({
        "schema_version": "lwe.snapshot.v1",
        "fixture_version": "0.1.0",
        "active_law_mode": "baseline_v0",
        "agent_private_state": [],
    });

    match decode_snapshot(&legacy_shape.to_string()) {
        Err(lwe_sim::persistence::SnapshotError::UnsupportedSchemaVersion(version)) => {
            assert_eq!(version, "lwe.snapshot.v1");
        }
        Err(error) => panic!("legacy version should be rejected by version: {error}"),
        Ok(_) => panic!("legacy v1 layout must not be reinterpreted as v2"),
    }
}
