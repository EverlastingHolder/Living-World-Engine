mod m2_support;

use lwe_sim::engine::{Disposition, Engine, KnowledgeSource, SubmitOutcome};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{
    ActorId, DesiredEffect, ProposedInteraction, RequestId, RouteId, StructureId,
};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;
use serde_json::json;

fn engine() -> Engine {
    Engine::new(load_old_crossing_v0().unwrap()).unwrap()
}

fn observe(id: &str, actor: &str, minute: u64) -> ProposedInteraction {
    ProposedInteraction::observe_structure(
        RequestId::new(id),
        ActorId::new(actor),
        StructureId::new("BRIDGE"),
        SimMinute::new(minute),
    )
}

fn tell(
    id: &str,
    actor: &str,
    recipient: &str,
    condition: u16,
    minute: u64,
) -> ProposedInteraction {
    ProposedInteraction::tell_condition(
        RequestId::new(id),
        ActorId::new(actor),
        ActorId::new(recipient),
        StructureId::new("BRIDGE"),
        condition,
        SimMinute::new(minute),
    )
}

fn records<'a>(engine: &'a Engine, actor: &str) -> &'a [lwe_sim::engine::KnowledgeRecord] {
    engine.knowledge_of(&ActorId::new(actor))
}

fn advance(engine: &mut Engine, minute: u64) {
    engine.advance_to(SimMinute::new(minute)).unwrap();
}

#[test]
fn observation_is_local_and_reveals_only_structure_condition() {
    let mut e = engine();
    let before = e.world().clone();
    assert!(matches!(e.submit(observe("O1", "N1", 0)).unwrap(),
        SubmitOutcome::Resolved(r) if r.disposition == Disposition::Succeeded));
    let record = &records(&e, "N1")[0];
    assert_eq!(record.structure_id, StructureId::new("BRIDGE"));
    assert_eq!(record.condition, 40);
    assert_eq!(record.source, KnowledgeSource::DirectObservation);
    assert_eq!(record.observed_at, Some(SimMinute::new(0)));
    assert_eq!(record.received_at, SimMinute::new(0));
    for actor in ["N2", "N4", "N5", "N6"] {
        assert!(records(&e, actor).is_empty());
    }
    {
        let actor = "N4";
        let out = e.submit(observe(&format!("O_{actor}"), actor, 0)).unwrap();
        let SubmitOutcome::Resolved(r) = out else {
            panic!("expected rejection")
        };
        assert_eq!(r.disposition, Disposition::RejectedBeforeAttempt);
        assert!(records(&e, actor).is_empty());
        assert!(!r.actor_feedback.contains("40"));
        assert!(!r.actor_feedback.contains("N1"));
    }
    assert_eq!(e.world(), &before);
}

#[test]
fn opposite_endpoint_can_observe_only_on_request() {
    let mut e = engine();
    e.submit(observe("A_OBS", "N1", 0)).unwrap();
    assert!(records(&e, "N5").is_empty());
    assert!(records(&e, "N6").is_empty());
    assert!(matches!(e.submit(observe("B_OBS", "N5", 0)).unwrap(),
        SubmitOutcome::Resolved(r) if r.disposition == Disposition::Succeeded));
    let record = &records(&e, "N5")[0];
    assert_eq!(record.condition, 40);
    assert_eq!(record.source, KnowledgeSource::DirectObservation);
    assert_eq!(record.observed_at, Some(SimMinute::new(0)));
    assert!(records(&e, "N6").is_empty());
}

#[test]
fn addressed_conversation_delivers_claim_after_one_minute_and_is_idempotent() {
    let mut e = engine();
    e.submit(observe("O", "N1", 0)).unwrap();
    let before = e.world().clone();
    let message = tell("T", "N1", "N2", 80, 0);
    assert!(matches!(
        e.submit(message.clone()).unwrap(),
        SubmitOutcome::Scheduled { .. }
    ));
    assert!(records(&e, "N2").is_empty());
    advance(&mut e, 1);
    let received = &records(&e, "N2")[0];
    assert_eq!(received.condition, 80); // A lie is still a message.
    assert_eq!(received.source, KnowledgeSource::ToldBy(ActorId::new("N1")));
    assert_eq!(received.observed_at, None); // The claimed value was never observed.
    assert_eq!(received.received_at, SimMinute::new(1));
    assert!(records(&e, "N3").is_empty());
    assert!(records(&e, "N5").is_empty());
    assert_eq!(e.world(), &before);
    e.submit(message).unwrap();
    advance(&mut e, 2);
    assert_eq!(records(&e, "N2").len(), 1);
}

#[test]
fn truthful_report_preserves_original_observation_and_delivery_times() {
    let mut e = engine();
    e.submit(observe("O", "N1", 0)).unwrap();
    advance(&mut e, 5);
    e.submit(tell("T", "N1", "N2", 40, 5)).unwrap();
    let mut resumed = decode_snapshot(&encode_snapshot(&e).unwrap()).unwrap();
    advance(&mut e, 6);
    advance(&mut resumed, 6);
    let record = &records(&e, "N2")[0];
    assert_eq!(record.observed_at, Some(SimMinute::new(0)));
    assert_eq!(record.received_at, SimMinute::new(6));
    assert_eq!(records(&e, "N2"), records(&resumed, "N2"));
    let restored = decode_snapshot(&encode_snapshot(&e).unwrap()).unwrap();
    assert_eq!(records(&e, "N2"), records(&restored, "N2"));
    assert_eq!(e.events(), resumed.events());
    assert_eq!(
        encode_snapshot(&e).unwrap(),
        encode_snapshot(&resumed).unwrap()
    );
}

#[test]
fn leaving_recipient_interrupts_conversation_without_delivery() {
    let mut e = engine();
    e.submit(observe("O", "N1", 0)).unwrap();
    e.submit(tell("T", "N1", "N2", 40, 0)).unwrap();
    e.submit(ProposedInteraction::begin_travel(
        RequestId::new("MOVE"),
        ActorId::new("N2"),
        RouteId::new("ROUTE_AF"),
        SimMinute::new(0),
    ))
    .unwrap();
    advance(&mut e, 1);
    assert!(records(&e, "N2").is_empty());
    assert!(records(&e, "N3").is_empty());
}

#[test]
fn source_and_time_cannot_be_injected_in_message_payload() {
    let mut e = engine();
    let mut p = tell("BAD", "N1", "N2", 80, 0);
    p.desired_effects = vec![DesiredEffect::new(
        "tell_condition",
        json!({
            "recipient_id":"N2", "structure_id":"BRIDGE", "condition":80,
            "source_id":"N3", "observed_at":0, "received_at":0
        }),
    )];
    e.submit(p).unwrap();
    advance(&mut e, 1);
    assert!(records(&e, "N2").is_empty());
}

#[test]
fn repaired_bridge_news_reaches_only_the_addressed_listener() {
    let mut e = m2_support::funded_builder();
    for (id, end) in [("S1", 240), ("S2", 480)] {
        let p = ProposedInteraction::start_repair(
            RequestId::new(id),
            ActorId::new("N1"),
            StructureId::new("BRIDGE"),
            e.now(),
        );
        assert!(matches!(
            e.submit(p).unwrap(),
            SubmitOutcome::Scheduled { .. }
        ));
        advance(&mut e, end);
    }
    assert_eq!(
        e.world().structure_condition(&StructureId::new("BRIDGE")),
        Some((80, 100))
    );
    e.submit(observe("OBS_REPAIRED", "N1", 480)).unwrap();
    assert_eq!(
        records(&e, "N1").last().unwrap().observed_at,
        Some(SimMinute::new(480))
    );
    assert!(records(&e, "N5").is_empty());
    assert!(records(&e, "N6").is_empty());
    e.submit(ProposedInteraction::begin_travel(
        RequestId::new("CROSS"),
        ActorId::new("N1"),
        RouteId::new("ROUTE_AB"),
        SimMinute::new(480),
    ))
    .unwrap();
    advance(&mut e, 510);
    assert!(records(&e, "N5").is_empty());
    e.submit(tell("NEWS", "N1", "N5", 80, 510)).unwrap();
    assert!(records(&e, "N5").is_empty());
    advance(&mut e, 511);
    let news = records(&e, "N5").last().unwrap();
    assert_eq!(news.condition, 80);
    assert_eq!(news.source, KnowledgeSource::ToldBy(ActorId::new("N1")));
    assert_eq!(news.observed_at, Some(SimMinute::new(480)));
    assert_eq!(news.received_at, SimMinute::new(511));
    assert!(records(&e, "N6").is_empty());
}

#[test]
fn empty_structure_id_is_rejected_before_conversation() {
    let mut e = engine();
    let mut p = tell("EMPTY", "N1", "N2", 80, 0);
    p.desired_effects = vec![DesiredEffect::new(
        "tell_condition",
        json!({"recipient_id":"N2", "structure_id":" ", "condition":80}),
    )];
    assert!(matches!(e.submit(p).unwrap(), SubmitOutcome::Resolved(r)
        if r.disposition == Disposition::RejectedBeforeAttempt));
    advance(&mut e, 1);
    assert!(records(&e, "N2").is_empty());
}
