mod old_crossing;

use lwe_sim::engine::{Disposition, Engine, EngineError, InputTraceRecord, SubmitOutcome};
use lwe_sim::fixture::{Fixture, FixtureError};
use lwe_sim::model::{
    ActorId, DesiredEffect, EntityId, ProposedInteraction, RequestId, ResourceId, RouteId,
    StockLotId, StructureId,
};
use lwe_sim::runtime::SimMinute;

#[test]
fn fixture_loads_reference_counts_and_totals() {
    let fixture = old_crossing::fixture();
    let world = fixture.world();

    assert_eq!(world.locations().len(), 3);
    assert_eq!(world.routes().len(), 3);
    assert_eq!(world.actors().len(), 7);
    assert_eq!(world.structures().len(), 1);
    assert_eq!(world.stock_lots().len(), 14);
    assert_eq!(world.total_quantity(&ResourceId::new("wood")), Some(12));
    assert_eq!(world.total_quantity(&ResourceId::new("grain")), Some(11));
    assert_eq!(world.total_quantity(&ResourceId::new("coin")), Some(56));
}

#[test]
fn fixture_preserves_private_and_historical_data_without_scheduling_it() {
    let fixture = old_crossing::fixture();

    assert_eq!(fixture.private_beliefs().len(), 7);
    assert!(fixture.private_beliefs().iter().any(|belief| {
        belief.owner_id == ActorId::new("N5")
            && belief.subject_id == "BRIDGE"
            && belief.observed_at_minute.value() == -720
    }));
    assert_eq!(fixture.prehistory().len(), 1);
    assert_eq!(fixture.prehistory()[0].id, "H1");
    assert!(fixture.initial_active_works().is_empty());
    assert!(fixture.initial_scheduled_external_commands().is_empty());
}

#[test]
fn fixture_records_graph_conditions_and_simulation_limits() {
    let fixture = old_crossing::fixture();
    let world = fixture.world();
    let direct = world
        .route(&RouteId::new("ROUTE_AB"))
        .expect("route exists");

    assert_eq!(direct.duration_minutes.value(), 30);
    assert_eq!(
        direct.requirement.as_ref().map(|r| r.minimum_condition),
        Some(80)
    );
    assert_eq!(
        world.structure_condition(&StructureId::new("BRIDGE")),
        Some((40, 100))
    );
    assert_eq!(fixture.simulation().common_snapshot_minute.value(), 120);
    assert_eq!(fixture.simulation().first_branch_input_minute.value(), 121);
    assert_eq!(fixture.simulation().comparison_end_minute.value(), 4320);
}

#[test]
fn fixture_rejects_unknown_or_unsupported_initial_active_work() {
    let json = include_str!("../../../scenarios/old_crossing/fixture.v0.json");
    let mut value: serde_json::Value = serde_json::from_str(json).expect("valid JSON");
    value["initial_active_works"] = serde_json::json!([{"id":"W1"}]);

    assert!(matches!(
        Fixture::from_json_str(&value.to_string()),
        Err(FixtureError::UnsupportedInitialWork)
    ));
}

#[test]
fn one_entity_identity_can_carry_actor_and_structure_components() {
    let json = include_str!("../../../scenarios/old_crossing/fixture.v0.json");
    let mut value: serde_json::Value = serde_json::from_str(json).expect("valid JSON");
    value["actors"][0]["id"] = serde_json::json!("BRIDGE");
    value["stock_lots"][0]["holder_id"] = serde_json::json!("BRIDGE");
    value["stock_lots"][0]["legal_owner_id"] = serde_json::json!("BRIDGE");
    value["stock_lots"][1]["holder_id"] = serde_json::json!("BRIDGE");
    value["stock_lots"][1]["legal_owner_id"] = serde_json::json!("BRIDGE");
    value["initial_private_beliefs"][0]["owner_id"] = serde_json::json!("BRIDGE");

    let composed = Fixture::from_json_str(&value.to_string()).expect("components compose");
    assert!(
        composed
            .world()
            .actors()
            .contains_key(&ActorId::new("BRIDGE"))
    );
    assert!(
        composed
            .world()
            .structures()
            .contains_key(&StructureId::new("BRIDGE"))
    );
    assert_eq!(
        composed
            .world()
            .entities()
            .iter()
            .filter(|id| id.as_str() == "BRIDGE")
            .count(),
        1
    );
}

#[test]
fn fixture_rejects_duplicate_identity_inside_the_same_component_kind() {
    let json = include_str!("../../../scenarios/old_crossing/fixture.v0.json");
    let mut value: serde_json::Value = serde_json::from_str(json).expect("valid JSON");
    value["actors"][1]["id"] = serde_json::json!("N1");

    assert!(matches!(
        Fixture::from_json_str(&value.to_string()),
        Err(FixtureError::InvalidWorld(_))
    ));
}

#[test]
fn fixture_rejects_route_condition_on_a_structure_that_spans_another_route() {
    let json = include_str!("../../../scenarios/old_crossing/fixture.v0.json");
    let mut value: serde_json::Value = serde_json::from_str(json).expect("valid JSON");
    value["structures"][0]["spans_route_id"] = serde_json::json!("ROUTE_AF");

    assert!(matches!(
        Fixture::from_json_str(&value.to_string()),
        Err(FixtureError::InvalidWorld(_))
    ));
}

#[test]
fn blocked_bridge_does_not_mutate_actor_position_or_emit_fact_event() {
    let fixture = old_crossing::fixture();
    let mut engine = Engine::new(fixture).expect("engine starts from valid fixture");
    let result = engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_BLOCKED"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AB"),
            SimMinute::new(0),
        ))
        .expect("well-formed proposal has a domain result");

    let SubmitOutcome::Resolved(resolution) = result else {
        panic!("same-minute request should resolve");
    };
    assert_eq!(resolution.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(
        engine.world().actor(&ActorId::new("N1")).unwrap().position,
        lwe_sim::model::Position::AtLocation(lwe_sim::model::LocationId::new("A"))
    );
    assert!(engine.events().is_empty());
}

#[test]
fn travel_occupies_exactly_one_transit_position_until_inclusive_arrival() {
    let mut engine = Engine::new(old_crossing::fixture()).expect("valid world");
    let result = engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_TRAVEL"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();

    assert!(matches!(result, SubmitOutcome::Resolved(_)));
    assert!(matches!(
        engine.world().actor(&ActorId::new("N1")).unwrap().position,
        lwe_sim::model::Position::InTransit { arrival_minute, .. }
            if arrival_minute == SimMinute::new(120)
    ));
    engine.advance_to(SimMinute::new(119)).unwrap();
    assert!(matches!(
        engine.world().actor(&ActorId::new("N1")).unwrap().position,
        lwe_sim::model::Position::InTransit { .. }
    ));
    engine.advance_to(SimMinute::new(120)).unwrap();
    assert_eq!(
        engine.world().actor(&ActorId::new("N1")).unwrap().position,
        lwe_sim::model::Position::AtLocation(lwe_sim::model::LocationId::new("F"))
    );
}

#[test]
fn authorized_partial_possession_transfer_preserves_owner_and_conserves_stock() {
    let mut engine = Engine::new(old_crossing::fixture()).expect("valid world");
    let before = engine.world().total_quantity(&ResourceId::new("wood"));
    let result = engine
        .submit(ProposedInteraction::transfer_possession(
            RequestId::new("R_TRANSFER"),
            ActorId::new("N1"),
            StockLotId::new("LOT_N1_WOOD"),
            1,
            ActorId::new("N2"),
            SimMinute::new(0),
        ))
        .unwrap();
    let SubmitOutcome::Resolved(resolution) = result else {
        panic!("same-minute transfer should resolve");
    };

    assert_eq!(resolution.disposition, Disposition::Succeeded);
    assert_eq!(
        engine.world().total_quantity(&ResourceId::new("wood")),
        before
    );
    assert_eq!(
        engine
            .world()
            .stock_lot(&StockLotId::new("LOT_N1_WOOD"))
            .unwrap()
            .quantity,
        1
    );
    let transferred: Vec<_> = engine
        .world()
        .stock_lots()
        .values()
        .filter(|lot| {
            lot.holder_id == EntityId::new("N2") && lot.resource == ResourceId::new("wood")
        })
        .collect();
    assert_eq!(transferred.len(), 1);
    assert_eq!(transferred[0].quantity, 1);
    assert_eq!(transferred[0].legal_owner_id, EntityId::new("N1"));
}

#[test]
fn unsupported_effect_is_honestly_reported_without_factual_mutation() {
    let mut engine = Engine::new(old_crossing::fixture()).expect("valid world");
    let before = engine.world().clone();
    let request = ProposedInteraction {
        request_id: RequestId::new("R_RAFT"),
        actor_id: ActorId::new("N1"),
        desired_effects: vec![DesiredEffect::new(
            "construct_raft",
            serde_json::json!({"material":"wood","target":"ROUTE_AB"}),
        )],
        referenced_entities: vec![EntityId::new("ROUTE_AB")],
        method_hint: Some("invent_raft_crossing".to_owned()),
        preconditions_from_actor_view: None,
        submitted_at_minute: SimMinute::new(0),
    };

    let SubmitOutcome::Resolved(resolution) = engine.submit(request).unwrap() else {
        panic!("same-minute proposal should resolve");
    };
    assert_eq!(
        resolution.disposition,
        Disposition::UnsupportedByCurrentModel
    );
    assert_eq!(engine.world(), &before);
    assert!(engine.events().is_empty());
}

#[test]
fn request_id_retries_are_idempotent_and_conflicting_reuse_is_rejected() {
    let mut engine = Engine::new(old_crossing::fixture()).expect("valid world");
    let request = ProposedInteraction::transfer_possession(
        RequestId::new("R_IDEMPOTENT"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        1,
        ActorId::new("N2"),
        SimMinute::new(0),
    );
    let first = engine.submit(request.clone()).unwrap();
    let events_after_first = engine.events().len();
    assert_eq!(engine.submit(request.clone()).unwrap(), first);
    assert_eq!(engine.events().len(), events_after_first);

    let conflicting = ProposedInteraction::transfer_possession(
        RequestId::new("R_IDEMPOTENT"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        1,
        ActorId::new("N3"),
        SimMinute::new(0),
    );
    assert_eq!(
        engine.submit(conflicting),
        Err(EngineError::RequestIdConflict)
    );
    assert_eq!(engine.events().len(), events_after_first);
}

#[test]
fn control_trace_preserves_submit_advance_interleaving() {
    let mut original = Engine::new(old_crossing::fixture()).unwrap();
    original
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_LEG_1"),
            ActorId::new("N3"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();
    original.advance_to(SimMinute::new(120)).unwrap();
    original
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_LEG_2"),
            ActorId::new("N3"),
            RouteId::new("ROUTE_FB"),
            SimMinute::new(120),
        ))
        .unwrap();
    original.advance_to(SimMinute::new(300)).unwrap();

    assert!(matches!(
        original.input_trace()[0],
        InputTraceRecord::Submit(_)
    ));
    assert_eq!(
        original.input_trace()[1],
        InputTraceRecord::AdvanceTo(SimMinute::new(120))
    );
    assert!(matches!(
        original.input_trace()[2],
        InputTraceRecord::Submit(_)
    ));
    assert_eq!(
        original.input_trace()[3],
        InputTraceRecord::AdvanceTo(SimMinute::new(300))
    );

    let trace = original.input_trace().to_vec();
    let mut replay = Engine::new(old_crossing::fixture()).unwrap();
    for record in trace {
        match record {
            InputTraceRecord::Submit(proposal) => {
                replay.submit(proposal).unwrap();
            }
            InputTraceRecord::AdvanceTo(target) => replay.advance_to(target).unwrap(),
        }
    }
    assert_eq!(replay.world(), original.world());
    assert_eq!(replay.events(), original.events());
}

#[test]
fn exact_trace_replay_consumes_recorded_request_id_conflicts_and_continues() {
    let mut original = Engine::new(old_crossing::fixture()).unwrap();
    let accepted = ProposedInteraction::transfer_possession(
        RequestId::new("R_CONFLICT_REPLAY"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        1,
        ActorId::new("N2"),
        SimMinute::new(5),
    );
    original.submit(accepted.clone()).unwrap();
    let conflicting = ProposedInteraction::transfer_possession(
        RequestId::new("R_CONFLICT_REPLAY"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        1,
        ActorId::new("N3"),
        SimMinute::new(5),
    );
    assert_eq!(
        original.submit(conflicting),
        Err(EngineError::RequestIdConflict)
    );
    original.advance_to(SimMinute::new(5)).unwrap();

    let trace = original.input_trace().to_vec();
    let mut replay = Engine::new(old_crossing::fixture()).unwrap();
    for record in trace {
        replay.apply_input_record(record).unwrap();
    }

    assert_eq!(replay.world(), original.world());
    assert_eq!(replay.events(), original.events());
    assert_eq!(replay.diagnostics(), original.diagnostics());
    assert_eq!(replay.input_trace(), original.input_trace());
}
