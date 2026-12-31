use lwe_sim::engine::{Disposition, Engine, OperationResolution, SubmitOutcome, WorldEventKind};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{
    ActorId, DesiredEffect, EntityId, LocationId, Position, ProposedInteraction, RequestId,
    RouteId, StructureId,
};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;
use serde_json::json;

fn engine() -> Engine {
    Engine::new(load_old_crossing_v0().expect("valid fixture")).expect("valid world")
}

fn attempt(actor: &str, route: &str) -> ProposedInteraction {
    ProposedInteraction::attempt_travel(
        RequestId::new("R_ATTEMPT"),
        ActorId::new(actor),
        RouteId::new(route),
        SimMinute::new(0),
    )
}

fn resolve(engine: &mut Engine, proposal: ProposedInteraction) -> OperationResolution {
    let SubmitOutcome::Resolved(result) = engine.submit(proposal).expect("domain response") else {
        panic!("same-minute input must resolve");
    };
    result
}

#[test]
fn blocked_attempt_records_only_the_observable_failure() {
    let mut engine = engine();
    let before = engine.world().clone();
    let result = resolve(&mut engine, attempt("N1", "ROUTE_AB"));
    assert_eq!(result.disposition, Disposition::AttemptFailed);
    assert_eq!(engine.world(), &before);
    assert_eq!(
        engine
            .world()
            .structure_condition(&StructureId::new("BRIDGE")),
        Some((40, 100))
    );
    assert_eq!(result.event_ids.len(), 1);
    assert_eq!(engine.events().len(), 1);
    assert_eq!(
        engine.events()[0].kind,
        WorldEventKind::TravelBlocked {
            route_id: RouteId::new("ROUTE_AB"),
            obstacle_id: StructureId::new("BRIDGE"),
        }
    );
    assert!(!result.actor_feedback.contains("40"));
    assert!(!result.actor_feedback.contains("80"));

    let mut resumed = decode_snapshot(&encode_snapshot(&engine).expect("encode")).expect("restore");
    resumed.advance_to(SimMinute::new(1000)).expect("advance");
    assert_eq!(resumed.world(), &before);
    assert_eq!(resumed.events(), engine.events());
}

#[test]
fn proposal_and_invalid_attempt_do_not_create_physical_facts() {
    let mut engine = engine();
    let before = engine.world().clone();
    let result = resolve(
        &mut engine,
        ProposedInteraction::begin_travel(
            RequestId::new("R_PROPOSE"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AB"),
            SimMinute::new(0),
        ),
    );
    assert_eq!(result.disposition, Disposition::RejectedBeforeAttempt);
    assert!(result.event_ids.is_empty());
    assert_eq!(engine.world(), &before);
    assert!(engine.events().is_empty());

    for (actor, route) in [("N1", "NO_ROUTE"), ("N1", "A"), ("N4", "ROUTE_AB")] {
        let mut engine = self::engine();
        let outcome = engine.submit(attempt(actor, route));
        if let Ok(SubmitOutcome::Resolved(result)) = outcome {
            assert_eq!(result.disposition, Disposition::RejectedBeforeAttempt);
            assert!(result.event_ids.is_empty());
        } else {
            assert!(
                outcome.is_err(),
                "invalid request must resolve or fail at submission"
            );
        }
        engine.advance_to(SimMinute::new(1000)).expect("advance");
        assert_eq!(engine.world(), &before);
        assert!(engine.events().is_empty());
    }
}

#[test]
fn player_and_npc_obey_the_same_travel_rules() {
    for route in ["ROUTE_AB", "ROUTE_AF"] {
        let mut outcomes = Vec::new();
        for actor in ["N1", "P"] {
            let mut engine = engine();
            let result = resolve(&mut engine, attempt(actor, route));
            let kinds: Vec<_> = engine
                .events()
                .iter()
                .map(|event| event.kind.clone())
                .collect();
            let position = engine
                .world()
                .actor(&ActorId::new(actor))
                .unwrap()
                .position
                .clone();
            outcomes.push((result.disposition, kinds, position));
        }
        assert_eq!(outcomes[0], outcomes[1], "{route}");
        if route == "ROUTE_AB" {
            assert_eq!(outcomes[0].0, Disposition::AttemptFailed);
            assert_eq!(outcomes[0].2, Position::AtLocation(LocationId::new("A")));
        } else {
            assert_eq!(outcomes[0].0, Disposition::Succeeded);
            assert!(matches!(
                outcomes[0].1.as_slice(),
                [WorldEventKind::TravelStarted { .. }]
            ));
        }
    }
}

#[test]
fn unsupported_raft_intention_does_not_create_or_move_anything() {
    let mut engine = engine();
    let before = engine.world().clone();
    let proposal = ProposedInteraction::new(
        RequestId::new("R_RAFT"),
        ActorId::new("N1"),
        vec![DesiredEffect::new(
            "construct_raft",
            json!({"material": "wood", "target": "ROUTE_AB"}),
        )],
        vec![EntityId::new("ROUTE_AB")],
        Some("invent_raft_crossing".to_owned()),
        None,
        SimMinute::new(0),
    );
    let result = resolve(&mut engine, proposal);
    assert_eq!(result.disposition, Disposition::UnsupportedByCurrentModel);
    assert!(result.event_ids.is_empty());
    engine.advance_to(SimMinute::new(1000)).expect("advance");
    assert_eq!(engine.world(), &before);
    assert!(engine.events().is_empty());
}
