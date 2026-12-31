use lwe_sim::engine::{Engine, EngineError, WorldEventKind};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{
    ActorId, LocationId, Position, ProposedInteraction, RequestId, RouteId, WorldState,
};
use lwe_sim::persistence::{SnapshotError, decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;

#[test]
fn new_world_rejects_transit_without_a_scheduled_arrival() {
    for start in [119, 120, 121] {
        let mut bootstrap = load_old_crossing_v0().unwrap().into_bootstrap().unwrap();
        let world = &bootstrap.world;
        let mut actors: Vec<_> = world.actors().values().cloned().collect();
        actors
            .iter_mut()
            .find(|actor| actor.id == ActorId::new("N1"))
            .unwrap()
            .position = Position::InTransit {
            route_id: RouteId::new("ROUTE_AF"),
            origin: LocationId::new("A"),
            destination: LocationId::new("F"),
            departure_minute: SimMinute::new(0),
            arrival_minute: SimMinute::new(120),
        };
        bootstrap.world = WorldState::from_parts(
            world.locations().values().cloned().collect(),
            world.routes().values().cloned().collect(),
            world.structures().values().cloned().collect(),
            actors,
            world.stock_lots().values().cloned().collect(),
        )
        .unwrap();
        bootstrap.config.start_minute = SimMinute::new(start);
        assert!(
            matches!(
                Engine::from_bootstrap(bootstrap),
                Err(EngineError::UnsupportedBootstrapTransit)
            ),
            "start at {start}"
        );
    }
}

#[test]
fn scheduled_travel_restores_and_arrives_once_at_the_boundary() {
    let mut live = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    live.submit(ProposedInteraction::begin_travel(
        RequestId::new("TRAVEL"),
        ActorId::new("N1"),
        RouteId::new("ROUTE_AF"),
        SimMinute::new(0),
    ))
    .unwrap();
    live.advance_to(SimMinute::new(10)).unwrap();
    let mut restored = decode_snapshot(&encode_snapshot(&live).unwrap()).unwrap();
    for minute in [119, 120, 300] {
        for engine in [&mut live, &mut restored] {
            engine.advance_to(SimMinute::new(minute)).unwrap();
            let position = &engine.world().actor(&ActorId::new("N1")).unwrap().position;
            if minute < 120 {
                assert!(matches!(position, Position::InTransit { .. }));
            } else {
                assert_eq!(position, &Position::AtLocation(LocationId::new("F")));
            }
            assert_eq!(
                engine
                    .events()
                    .iter()
                    .filter(|event| matches!(event.kind, WorldEventKind::TravelArrived { .. }))
                    .count(),
                usize::from(minute >= 120)
            );
        }
        let snapshot = encode_snapshot(&live).unwrap();
        assert_eq!(snapshot, encode_snapshot(&restored).unwrap());
        assert_eq!(
            snapshot,
            encode_snapshot(&decode_snapshot(&snapshot).unwrap()).unwrap()
        );
    }
    let started = live
        .events()
        .iter()
        .find(|event| matches!(event.kind, WorldEventKind::TravelStarted { .. }))
        .unwrap();
    let arrived = live
        .events()
        .iter()
        .find(|event| matches!(event.kind, WorldEventKind::TravelArrived { .. }))
        .unwrap();
    assert_eq!(arrived.at_minute, SimMinute::new(120));
    assert_eq!(arrived.parent_event_ids, vec![started.id]);
}

#[test]
fn snapshot_rejects_missing_duplicate_and_incomplete_arrivals() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("TRAVEL"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();
    let snapshot: serde_json::Value =
        serde_json::from_str(&encode_snapshot(&engine).unwrap()).unwrap();
    let mut missing = snapshot.clone();
    missing["scheduled_queue"] = serde_json::json!([]);
    assert!(
        matches!(decode_snapshot(&missing.to_string()), Err(SnapshotError::EngineRestore(ref error)) if error == "TransitTaskMismatch")
    );
    let mut duplicate = snapshot.clone();
    let mut task = duplicate["scheduled_queue"][0].clone();
    task["sequence"] = duplicate["next_sequence"].clone();
    duplicate["next_sequence"] =
        serde_json::json!(duplicate["next_sequence"].as_u64().unwrap() + 1);
    duplicate["scheduled_queue"]
        .as_array_mut()
        .unwrap()
        .push(task);
    assert!(
        matches!(decode_snapshot(&duplicate.to_string()), Err(SnapshotError::EngineRestore(ref error)) if error == "TransitTaskMismatch")
    );
    let mut incomplete = snapshot;
    incomplete["scheduled_queue"][0]["payload"]["payload"]
        .as_object_mut()
        .unwrap()
        .remove("destination");
    assert!(matches!(
        decode_snapshot(&incomplete.to_string()),
        Err(SnapshotError::InvalidJson(_))
    ));
}
