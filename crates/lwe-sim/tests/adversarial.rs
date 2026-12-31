use serde_json::{Value, json};

use lwe_sim::engine::WorldEventKind;
use lwe_sim::engine::{Disposition, Engine, EngineError, SubmitOutcome};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::fixture::parse_fixture;
use lwe_sim::model::{
    ActorId, DesiredEffect, EntityId, ProposedInteraction, RequestId, ResourceId, StockLotId,
};
use lwe_sim::persistence::{
    decode_inputs_jsonl, decode_snapshot, encode_events_jsonl, encode_inputs_jsonl, encode_snapshot,
};
use lwe_sim::runtime::SimMinute;

const FIXTURE_JSON: &str = include_str!("../../../scenarios/old_crossing/fixture.v0.json");

fn fixture_value() -> Value {
    serde_json::from_str(FIXTURE_JSON).expect("reference fixture JSON is valid")
}

fn transit_snapshot_value() -> Value {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_SNAPSHOT_TRANSIT"),
            ActorId::new("N1"),
            lwe_sim::model::RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();
    engine.advance_to(SimMinute::new(10)).unwrap();
    serde_json::from_str(&encode_snapshot(&engine).unwrap()).unwrap()
}

#[test]
fn rejects_route_with_unknown_endpoint() {
    let mut value = fixture_value();
    value["routes"][0]["to"] = json!("UNKNOWN_LOCATION");

    assert!(parse_fixture(&value.to_string()).is_err());
}

#[test]
fn rejects_negative_stock_quantity_and_overflowing_resource_total() {
    let mut negative_quantity = fixture_value();
    negative_quantity["stock_lots"][0]["quantity"] = json!(-1);
    assert!(parse_fixture(&negative_quantity.to_string()).is_err());

    let mut overflowing_total = fixture_value();
    overflowing_total["stock_lots"][0]["quantity"] = json!(u64::MAX);
    overflowing_total["stock_lots"][4]["quantity"] = json!(1_u64);
    assert!(parse_fixture(&overflowing_total.to_string()).is_err());
}

#[test]
fn rejects_unknown_fields_and_unsupported_initial_runtime_payloads() {
    let mut unknown_field = fixture_value();
    unknown_field["unrecognized_extension"] = json!({"must_not_be_ignored": true});
    assert!(parse_fixture(&unknown_field.to_string()).is_err());

    let mut active_work = fixture_value();
    active_work["initial_active_works"] = json!([{"id": "UNKNOWN_WORK"}]);
    assert!(parse_fixture(&active_work.to_string()).is_err());

    let mut external_input = fixture_value();
    external_input["initial_scheduled_external_commands"] = json!([{"kind": "UNSUPPORTED_ACTION"}]);
    assert!(parse_fixture(&external_input.to_string()).is_err());
}

#[test]
fn rejects_route_holder_without_supported_current_inventory_capability() {
    let mut value = fixture_value();
    value["stock_lots"][0]["holder_id"] = json!("ROUTE_AB");

    assert!(parse_fixture(&value.to_string()).is_err());
}

#[test]
fn rejects_route_owner_without_supported_current_ownership_capability() {
    let mut value = fixture_value();
    value["stock_lots"][0]["legal_owner_id"] = json!("ROUTE_AB");

    assert!(parse_fixture(&value.to_string()).is_err());
}

#[test]
fn empty_effect_proposal_is_unsupported_without_fact_changes() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let before = engine.world().clone();
    let proposal = ProposedInteraction::new(
        RequestId::new("R_EMPTY_EFFECT"),
        ActorId::new("N1"),
        vec![],
        vec![],
        None,
        None,
        SimMinute::new(0),
    );

    let SubmitOutcome::Resolved(resolution) = engine.submit(proposal).unwrap() else {
        panic!("same-minute empty proposal should resolve");
    };

    assert_eq!(
        resolution.disposition,
        Disposition::UnsupportedByCurrentModel
    );
    assert_eq!(engine.world(), &before);
    assert!(engine.events().is_empty());
}

#[test]
fn pending_request_id_conflict_does_not_replace_the_queued_payload() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let first = ProposedInteraction::transfer_possession(
        RequestId::new("R_PENDING_CONFLICT"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        2,
        ActorId::new("N2"),
        SimMinute::new(10),
    );
    assert_eq!(
        engine.submit(first).unwrap(),
        SubmitOutcome::Pending {
            request_id: RequestId::new("R_PENDING_CONFLICT"),
        }
    );

    let conflicting = ProposedInteraction::transfer_possession(
        RequestId::new("R_PENDING_CONFLICT"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        2,
        ActorId::new("N3"),
        SimMinute::new(10),
    );
    assert_eq!(
        engine.submit(conflicting),
        Err(EngineError::RequestIdConflict)
    );
    engine.advance_to(SimMinute::new(10)).unwrap();

    assert_eq!(
        engine.world().total_quantity(&ResourceId::new("wood")),
        Some(12)
    );
    let transferred_lot = engine
        .world()
        .stock_lot(&StockLotId::new("LOT_N1_WOOD"))
        .unwrap();
    assert_eq!(transferred_lot.quantity, 2);
    assert_eq!(transferred_lot.holder_id, EntityId::new("N2"));
    assert_eq!(transferred_lot.legal_owner_id, EntityId::new("N1"));
    assert!(engine.world().stock_lots().values().any(|lot| {
        lot.holder_id == EntityId::new("N2")
            && lot.resource == ResourceId::new("wood")
            && lot.quantity == 2
    }));
    let n3_initial_wood = engine
        .world()
        .stock_lot(&StockLotId::new("LOT_N3_WOOD"))
        .unwrap();
    assert_eq!(n3_initial_wood.holder_id, EntityId::new("N3"));
    assert_eq!(n3_initial_wood.quantity, 1);
    assert_eq!(engine.events().len(), 1);
}

#[test]
fn distinct_same_time_requests_contending_for_one_lot_commit_only_the_first_transfer() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let source_lot = StockLotId::new("LOT_N1_WOOD");
    let source_quantity = engine.world().stock_lot(&source_lot).unwrap().quantity;
    let before_total = engine.world().total_quantity(&ResourceId::new("wood"));
    let first = ProposedInteraction::transfer_possession(
        RequestId::new("R_LAST_LOT_FIRST"),
        ActorId::new("N1"),
        source_lot.clone(),
        source_quantity,
        ActorId::new("N2"),
        SimMinute::new(20),
    );
    let second = ProposedInteraction::transfer_possession(
        RequestId::new("R_LAST_LOT_SECOND"),
        ActorId::new("N1"),
        source_lot.clone(),
        source_quantity,
        ActorId::new("N2"),
        SimMinute::new(20),
    );

    assert!(matches!(
        engine.submit(first).unwrap(),
        SubmitOutcome::Pending { .. }
    ));
    assert!(matches!(
        engine.submit(second).unwrap(),
        SubmitOutcome::Pending { .. }
    ));
    engine.advance_to(SimMinute::new(20)).unwrap();

    let source = engine.world().stock_lot(&source_lot).unwrap();
    assert_eq!(source.quantity, source_quantity);
    assert_eq!(source.holder_id, EntityId::new("N2"));
    assert_eq!(source.legal_owner_id, EntityId::new("N1"));
    assert_eq!(
        engine.world().total_quantity(&ResourceId::new("wood")),
        before_total
    );
    assert_eq!(engine.events().len(), 1);
    assert!(matches!(
        engine.events()[0].kind,
        WorldEventKind::StockPossessionTransferred { quantity, .. }
            if quantity == source_quantity
    ));
    assert!(engine.diagnostics().iter().any(|record| {
        record.request_id == RequestId::new("R_LAST_LOT_FIRST")
            && record.disposition == Some(Disposition::Succeeded)
    }));
    assert!(engine.diagnostics().iter().any(|record| {
        record.request_id == RequestId::new("R_LAST_LOT_SECOND")
            && record.disposition == Some(Disposition::RejectedBeforeAttempt)
    }));
}

#[test]
fn possession_holder_without_legal_ownership_cannot_transfer_the_lot() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let first = ProposedInteraction::transfer_possession(
        RequestId::new("R_ORIGINAL_TRANSFER"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        1,
        ActorId::new("N2"),
        SimMinute::new(0),
    );
    assert!(matches!(
        engine.submit(first).unwrap(),
        SubmitOutcome::Resolved(_)
    ));
    let held_but_not_owned = engine
        .world()
        .stock_lots()
        .values()
        .find(|lot| {
            lot.holder_id == EntityId::new("N2")
                && lot.legal_owner_id == EntityId::new("N1")
                && lot.resource == ResourceId::new("wood")
        })
        .unwrap()
        .id
        .clone();
    let before = engine.world().clone();
    let event_count = engine.events().len();

    let next = ProposedInteraction::transfer_possession(
        RequestId::new("R_UNAUTHORIZED_RETRANSFER"),
        ActorId::new("N2"),
        held_but_not_owned,
        1,
        ActorId::new("N3"),
        SimMinute::new(0),
    );
    let SubmitOutcome::Resolved(resolution) = engine.submit(next).unwrap() else {
        panic!("same-minute attempt should resolve");
    };

    assert_eq!(resolution.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(engine.world(), &before);
    assert_eq!(engine.events().len(), event_count);
}

#[test]
fn transfer_to_non_colocated_recipient_is_rejected_without_fact_changes() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let before = engine.world().clone();
    let proposal = ProposedInteraction::transfer_possession(
        RequestId::new("R_NONLOCAL_TRANSFER"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N1_WOOD"),
        1,
        ActorId::new("N4"),
        SimMinute::new(0),
    );

    let SubmitOutcome::Resolved(resolution) = engine.submit(proposal).unwrap() else {
        panic!("same-minute request should resolve");
    };

    assert_eq!(resolution.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(engine.world(), &before);
    assert!(engine.events().is_empty());
}

#[test]
fn empty_or_whitespace_request_ids_are_rejected_without_mutation() {
    for request_id in ["", "   ", "\t\n"] {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        let before = engine.world().clone();
        let proposal = ProposedInteraction::begin_travel(
            RequestId::new(request_id),
            ActorId::new("N1"),
            lwe_sim::model::RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        );

        let result = engine.submit(proposal);
        let rejected = match result {
            Err(_) => true,
            Ok(SubmitOutcome::Resolved(resolution)) => {
                resolution.disposition == Disposition::RejectedBeforeAttempt
            }
            Ok(SubmitOutcome::Pending { .. } | SubmitOutcome::Scheduled { .. }) => false,
        };

        assert!(rejected, "request id {request_id:?} must be rejected");
        assert_eq!(engine.world(), &before);
        assert!(engine.events().is_empty());
    }
}

#[test]
fn two_snapshot_load_continue_cycles_match_uninterrupted_run_and_replay() {
    let mut resumed_once = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    resumed_once
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_REPLAY_TRAVEL"),
            ActorId::new("N1"),
            lwe_sim::model::RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();
    resumed_once.advance_to(SimMinute::new(10)).unwrap();

    let first_snapshot = encode_snapshot(&resumed_once).unwrap();
    let mut resumed_once = decode_snapshot(&first_snapshot).unwrap();
    resumed_once.advance_to(SimMinute::new(120)).unwrap();
    let pending = ProposedInteraction::new(
        RequestId::new("R_REPLAY_PENDING_UNSUPPORTED"),
        ActorId::new("N1"),
        vec![DesiredEffect::new(
            "unmodeled_future_effect",
            json!({"target":"BRIDGE"}),
        )],
        vec![EntityId::new("BRIDGE")],
        None,
        None,
        SimMinute::new(150),
    );
    assert!(matches!(
        resumed_once.submit(pending.clone()).unwrap(),
        SubmitOutcome::Pending { .. }
    ));
    let conflicting_pending = ProposedInteraction::begin_travel(
        RequestId::new("R_REPLAY_PENDING_UNSUPPORTED"),
        ActorId::new("N1"),
        lwe_sim::model::RouteId::new("ROUTE_AB"),
        SimMinute::new(150),
    );
    assert_eq!(
        resumed_once.submit(conflicting_pending.clone()),
        Err(EngineError::RequestIdConflict)
    );

    let second_snapshot = encode_snapshot(&resumed_once).unwrap();
    let mut resumed_twice = decode_snapshot(&second_snapshot).unwrap();
    resumed_twice.advance_to(SimMinute::new(150)).unwrap();

    let mut uninterrupted = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    uninterrupted
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_REPLAY_TRAVEL"),
            ActorId::new("N1"),
            lwe_sim::model::RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();
    uninterrupted.advance_to(SimMinute::new(10)).unwrap();
    uninterrupted.advance_to(SimMinute::new(120)).unwrap();
    uninterrupted.submit(pending).unwrap();
    assert_eq!(
        uninterrupted.submit(conflicting_pending),
        Err(EngineError::RequestIdConflict)
    );
    uninterrupted.advance_to(SimMinute::new(150)).unwrap();

    assert_eq!(
        encode_snapshot(&resumed_twice).unwrap(),
        encode_snapshot(&uninterrupted).unwrap()
    );

    let trace = encode_inputs_jsonl(&resumed_twice).unwrap();
    let decoded_trace = decode_inputs_jsonl(&trace).unwrap();
    let mut replay = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    for record in decoded_trace {
        replay.apply_input_record(record).unwrap();
    }

    assert_eq!(
        encode_snapshot(&replay).unwrap(),
        encode_snapshot(&resumed_twice).unwrap()
    );
    assert_eq!(
        encode_events_jsonl(&replay).unwrap(),
        encode_events_jsonl(&resumed_twice).unwrap()
    );
}

#[test]
fn snapshot_restore_rejects_transit_position_without_matching_arrival_task() {
    let mut snapshot = transit_snapshot_value();
    snapshot["scheduled_queue"] = json!([]);

    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn snapshot_restore_rejects_duplicate_arrival_task_for_one_transit_actor() {
    let mut snapshot = transit_snapshot_value();
    let arrival = snapshot["scheduled_queue"][0].clone();
    let mut duplicate = arrival;
    duplicate["sequence"] = json!(0);
    snapshot["scheduled_queue"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);

    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn snapshot_restore_rejects_pending_input_payload_that_differs_from_ledger() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    engine
        .submit(ProposedInteraction::transfer_possession(
            RequestId::new("R_SNAPSHOT_PENDING_TRANSFER"),
            ActorId::new("N1"),
            StockLotId::new("LOT_N1_WOOD"),
            1,
            ActorId::new("N2"),
            SimMinute::new(20),
        ))
        .unwrap();
    let mut snapshot: Value = serde_json::from_str(&encode_snapshot(&engine).unwrap()).unwrap();
    snapshot["scheduled_queue"][0]["payload"]["payload"]["desired_effects"][0]["payload"]["target_actor_id"] =
        json!("N3");

    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn equal_due_input_uses_global_insertion_sequence_before_travel_arrival() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let second_leg = ProposedInteraction::begin_travel(
        RequestId::new("R_SECOND_LEG_FIRST_IN_QUEUE"),
        ActorId::new("N1"),
        lwe_sim::model::RouteId::new("ROUTE_FB"),
        SimMinute::new(120),
    );
    assert!(matches!(
        engine.submit(second_leg).unwrap(),
        SubmitOutcome::Pending { .. }
    ));

    let first_leg = ProposedInteraction::begin_travel(
        RequestId::new("R_FIRST_LEG_SECOND_IN_QUEUE"),
        ActorId::new("N1"),
        lwe_sim::model::RouteId::new("ROUTE_AF"),
        SimMinute::new(0),
    );
    assert!(matches!(
        engine.submit(first_leg).unwrap(),
        SubmitOutcome::Resolved(_)
    ));
    engine.advance_to(SimMinute::new(120)).unwrap();

    let second_leg_result = engine
        .diagnostics()
        .iter()
        .find(|record| record.request_id == RequestId::new("R_SECOND_LEG_FIRST_IN_QUEUE"))
        .unwrap();
    assert_eq!(
        second_leg_result.disposition,
        Some(Disposition::RejectedBeforeAttempt)
    );
    assert_eq!(
        engine.world().actor(&ActorId::new("N1")).unwrap().position,
        lwe_sim::model::Position::AtLocation(lwe_sim::model::LocationId::new("F"))
    );
    assert_eq!(engine.events().len(), 2);
}
