use serde_json::{Value, json};

use lwe_sim::engine::{
    CausalOrigin, Disposition, Engine, EventId, SubmitOutcome, WorldEvent, WorldEventKind,
};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{
    ActorId, EntityId, LocationId, ProposedInteraction, RequestId, RouteId, StockLotId,
};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;
use sha2::{Digest, Sha256};

fn snapshot_value(engine: &Engine) -> Value {
    serde_json::from_str(&encode_snapshot(engine).expect("snapshot encodes"))
        .expect("snapshot is JSON")
}

fn transit_snapshot_for_n1() -> Value {
    let engine = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    let mut engine = engine;
    engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_FORGED_TRANSIT"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .expect("travel starts");
    snapshot_value(&engine)
}

fn set_event_prefix(snapshot: &mut Value, records: &[Value]) {
    let mut lines = records
        .iter()
        .map(|record| serde_json::to_string(record).expect("event record encodes"))
        .collect::<Vec<_>>()
        .join("\n");
    if !lines.is_empty() {
        lines.push('\n');
    }
    snapshot["event_log_cursor"] = json!(records.len());
    snapshot["event_log_prefix_utf8"] = json!(lines);
    snapshot["event_log_prefix_sha256"] = json!(format!("{:x}", Sha256::digest(lines.as_bytes())));
}

fn event_records(snapshot: &Value) -> Vec<Value> {
    snapshot["event_log_prefix_utf8"]
        .as_str()
        .expect("snapshot event prefix is text")
        .lines()
        .map(|line| serde_json::from_str(line).expect("event line is JSON"))
        .collect()
}

#[test]
fn snapshot_restore_rejects_private_payload_for_unknown_actor() {
    let engine = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    let mut snapshot = snapshot_value(&engine);
    snapshot["agent_private_state"]["agents"]["NO_SUCH_ACTOR"] = json!({"untrusted": "payload"});

    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn restore_preserves_ordered_history_across_many_travel_cycles() {
    let mut engine = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    let mut now = SimMinute::new(0);
    for index in 0..100 {
        engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new(format!("R_INDEXED_HISTORY_{index}")),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                now,
            ))
            .expect("travel starts");
        now = SimMinute::new(now.value() + 120);
        engine.advance_to(now).expect("travel arrival completes");
    }

    assert_eq!(engine.events().len(), 200);
    let encoded = encode_snapshot(&engine).expect("snapshot encodes");
    let restored = decode_snapshot(&encoded).expect("large event history restores");
    assert_eq!(restored.events(), engine.events());
    assert_eq!(restored.input_trace(), engine.input_trace());
    assert_eq!(
        encode_snapshot(&restored).expect("restored snapshot encodes"),
        encoded
    );
}

#[test]
fn snapshot_restore_rejects_pending_arrival_reassigned_to_another_actor() {
    let initial = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    let original_n1_position = serde_json::to_value(
        initial
            .world()
            .actor(&ActorId::new("N1"))
            .unwrap()
            .position
            .clone(),
    )
    .unwrap();
    let mut snapshot = transit_snapshot_for_n1();
    let n1_transit_position = snapshot["world_facts"]["actors"]["N1"]["position"].clone();
    snapshot["world_facts"]["actors"]["N1"]["position"] = original_n1_position;
    snapshot["world_facts"]["actors"]["N2"]["position"] = n1_transit_position;
    snapshot["scheduled_queue"][0]["payload"]["payload"]["actor_id"] = json!("N2");

    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn snapshot_restore_rejects_arrival_for_actor_other_than_its_parent_travel() {
    let mut engine = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_FORGED_ARRIVAL_ACTOR"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();
    engine.advance_to(SimMinute::new(120)).unwrap();
    let mut snapshot = snapshot_value(&engine);
    let mut records = event_records(&snapshot);
    records[1]["kind"]["travel_arrived"]["actor_id"] = json!("N2");
    set_event_prefix(&mut snapshot, &records);

    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn snapshot_restore_rejects_environment_or_other_transfer_events_without_a_supported_producer() {
    for origin in [CausalOrigin::Environment, CausalOrigin::Other] {
        let mut snapshot = snapshot_value(
            &Engine::new(load_old_crossing_v0().expect("fixture loads"))
                .expect("fixture engine initializes"),
        );
        let event = WorldEvent {
            id: EventId::new(0),
            at_minute: SimMinute::new(0),
            origin,
            actor_id: None,
            request_id: None,
            parent_event_ids: vec![],
            kind: WorldEventKind::StockPossessionTransferred {
                stock_lot_id: StockLotId::new("LOT_N1_WOOD"),
                transferred_lot_id: None,
                quantity: 12,
                target_actor_id: ActorId::new("N2"),
                legal_owner_id: EntityId::new("N1"),
            },
        };
        let event_value = serde_json::to_value(event).unwrap();
        set_event_prefix(&mut snapshot, &[event_value]);
        snapshot["next_event_sequence"] = json!(1);

        assert!(
            decode_snapshot(&snapshot.to_string()).is_err(),
            "M1 must reject a {:?} transfer event without a supported producer",
            origin
        );
    }
}

#[test]
fn snapshot_restore_rejects_travel_request_rewritten_as_a_transfer_fact() {
    let initial = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    let original_n1_position = serde_json::to_value(
        initial
            .world()
            .actor(&ActorId::new("N1"))
            .unwrap()
            .position
            .clone(),
    )
    .unwrap();
    let mut snapshot = transit_snapshot_for_n1();
    snapshot["world_facts"]["actors"]["N1"]["position"] = original_n1_position;
    snapshot["world_facts"]["stock_lots"]["LOT_N1_WOOD"]["holder_id"] = json!("N2");
    snapshot["scheduled_queue"] = json!([]);
    let mut records = event_records(&snapshot);
    records[0]["kind"] = json!({
        "stock_possession_transferred": {
            "stock_lot_id": "LOT_N1_WOOD",
            "transferred_lot_id": null,
            "quantity": 12,
            "target_actor_id": "N2",
            "legal_owner_id": "N1"
        }
    });
    set_event_prefix(&mut snapshot, &records);

    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn non_actor_causal_origins_are_representable_in_serialized_event_envelopes() {
    // This exercises the public data format only; the M1 engine does not produce these origins.
    let events = vec![
        WorldEvent {
            id: EventId::new(20),
            at_minute: SimMinute::new(30),
            origin: CausalOrigin::Environment,
            actor_id: None,
            request_id: None,
            parent_event_ids: vec![],
            kind: WorldEventKind::TravelArrived {
                actor_id: ActorId::new("N1"),
                route_id: RouteId::new("ROUTE_AF"),
                origin: LocationId::new("A"),
                destination: LocationId::new("F"),
            },
        },
        WorldEvent {
            id: EventId::new(21),
            at_minute: SimMinute::new(30),
            origin: CausalOrigin::Other,
            actor_id: None,
            request_id: None,
            parent_event_ids: vec![EventId::new(20)],
            kind: WorldEventKind::TravelArrived {
                actor_id: ActorId::new("N2"),
                route_id: RouteId::new("ROUTE_AF"),
                origin: LocationId::new("A"),
                destination: LocationId::new("F"),
            },
        },
    ];

    let encoded = serde_json::to_vec(&events).expect("typed events serialize");
    let decoded: Vec<WorldEvent> =
        serde_json::from_slice(&encoded).expect("typed events deserialize");

    assert_eq!(decoded, events);
    assert_eq!(decoded[0].origin, CausalOrigin::Environment);
    assert_eq!(decoded[1].origin, CausalOrigin::Other);
    assert_eq!(decoded[0].actor_id, None);
    assert_eq!(decoded[0].request_id, None);
}

#[test]
fn arrival_causality_and_reserved_event_ids_survive_interleaved_snapshot_resume() {
    let mut engine = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    for actor in ["N1", "N2"] {
        assert!(matches!(
            engine
                .submit(ProposedInteraction::begin_travel(
                    RequestId::new(format!("R_TRAVEL_{actor}")),
                    ActorId::new(actor),
                    RouteId::new("ROUTE_AF"),
                    SimMinute::new(0),
                ))
                .unwrap(),
            SubmitOutcome::Resolved(_)
        ));
    }
    assert_eq!(engine.events().len(), 2);
    assert_eq!(engine.events()[0].id, EventId::new(0));
    assert_eq!(engine.events()[1].id, EventId::new(2));

    engine.advance_to(SimMinute::new(60)).unwrap();
    let resumed = decode_snapshot(&encode_snapshot(&engine).unwrap()).unwrap();
    let mut engine = resumed;
    engine.advance_to(SimMinute::new(120)).unwrap();

    let events = engine.events();
    assert_eq!(events.len(), 4);
    assert_eq!(
        events
            .iter()
            .map(|event| event.id.value())
            .collect::<Vec<_>>(),
        [0, 2, 1, 3]
    );
    assert_eq!(events[2].origin, CausalOrigin::PhysicalProcess);
    assert_eq!(events[2].actor_id, None);
    assert_eq!(events[2].request_id, None);
    assert_eq!(events[2].parent_event_ids, vec![events[0].id]);
    assert_eq!(events[3].origin, CausalOrigin::PhysicalProcess);
    assert_eq!(events[3].actor_id, None);
    assert_eq!(events[3].request_id, None);
    assert_eq!(events[3].parent_event_ids, vec![events[1].id]);
    assert!(
        matches!(&events[2].kind, WorldEventKind::TravelArrived { actor_id, .. } if actor_id == &ActorId::new("N1"))
    );
    assert!(
        matches!(&events[3].kind, WorldEventKind::TravelArrived { actor_id, .. } if actor_id == &ActorId::new("N2"))
    );
}

#[test]
fn exhausted_partial_lot_allocator_rejects_without_world_or_event_mutation() {
    let engine = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    let mut snapshot = snapshot_value(&engine);
    snapshot["next_generated_lot_id"] = json!(u64::MAX);
    let mut engine = decode_snapshot(&snapshot.to_string()).expect("allocator state restores");
    let before_world = engine.world().clone();
    let before_events = engine.events().to_vec();

    let SubmitOutcome::Resolved(resolution) = engine
        .submit(ProposedInteraction::transfer_possession(
            RequestId::new("R_LOT_ALLOCATOR_EXHAUSTED"),
            ActorId::new("N1"),
            StockLotId::new("LOT_N1_WOOD"),
            1,
            ActorId::new("N2"),
            SimMinute::new(0),
        ))
        .expect("ordinary allocator exhaustion is a recorded rejection")
    else {
        panic!("same-minute transfer should resolve");
    };

    assert_eq!(resolution.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(engine.world(), &before_world);
    assert_eq!(engine.events(), before_events);
    assert_eq!(
        engine
            .world()
            .total_quantity(&lwe_sim::model::ResourceId::new("wood")),
        Some(12)
    );
}

#[test]
fn travel_cannot_partially_commit_when_two_event_ids_would_overflow() {
    let engine = Engine::new(load_old_crossing_v0().expect("fixture loads"))
        .expect("fixture engine initializes");
    let mut snapshot = snapshot_value(&engine);
    snapshot["next_event_sequence"] = json!(u64::MAX - 1);
    let mut engine = decode_snapshot(&snapshot.to_string()).expect("event allocator restores");
    let before_world = engine.world().clone();

    let SubmitOutcome::Resolved(resolution) = engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_EVENT_ALLOCATOR_EXHAUSTED"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .expect("event allocator exhaustion is a recorded rejection")
    else {
        panic!("same-minute travel should resolve");
    };

    assert_eq!(resolution.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(engine.world(), &before_world);
    assert!(engine.events().is_empty());
    let after = snapshot_value(&engine);
    assert_eq!(after["next_event_sequence"], json!(u64::MAX - 1));
    assert!(after["scheduled_queue"].as_array().unwrap().is_empty());
}
