mod m2_support;

use lwe_sim::engine::{Disposition, Engine, WorldEventKind};
use lwe_sim::fixture::Fixture;
use lwe_sim::model::{ActorId, EntityId, ProposedInteraction, RequestId, ResourceId, StockLotId};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;
use serde_json::json;

use m2_support::{accept, cancel, engine, funded_builder, gift, offer, resolve, succeeded, take};

#[test]
fn gift_requires_recipient_consent_and_survives_restore() {
    let mut engine = engine();
    let before = engine.world().clone();
    succeeded(&mut engine, offer("G1", "P", "N1", "LOT_P_WOOD", 2));
    assert_eq!(engine.world(), &before);
    assert!(matches!(
        engine.events().last().unwrap().kind,
        WorldEventKind::GiftOffered { .. }
    ));
    let mut engine = decode_snapshot(&encode_snapshot(&engine).unwrap()).unwrap();
    let wrong = resolve(&mut engine, accept("WRONG", "N2", "G1"));
    assert_eq!(wrong.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(engine.world(), &before);
    succeeded(&mut engine, accept("ACCEPT", "N1", "G1"));
    assert!(matches!(
        engine.events().last().unwrap().kind,
        WorldEventKind::GiftAccepted { .. }
    ));
    let remainder = engine
        .world()
        .stock_lot(&StockLotId::new("LOT_P_WOOD"))
        .unwrap();
    assert_eq!(
        (
            remainder.quantity,
            &remainder.holder_id,
            &remainder.legal_owner_id
        ),
        (1, &EntityId::new("P"), &EntityId::new("P"))
    );
    let received: Vec<_> = engine
        .world()
        .stock_lots()
        .values()
        .filter(|lot| {
            lot.resource == ResourceId::new("wood")
                && lot.holder_id == EntityId::new("N1")
                && lot.legal_owner_id == EntityId::new("N1")
        })
        .collect();
    assert_eq!(received.len(), 2);
    assert_eq!(received.iter().map(|lot| lot.quantity).sum::<u64>(), 4);
    assert_ne!(received[0].id, received[1].id);
    assert_eq!(
        engine.world().total_quantity(&ResourceId::new("wood")),
        Some(12)
    );
    let restored = decode_snapshot(&encode_snapshot(&engine).unwrap()).unwrap();
    assert_eq!(restored.world(), engine.world());
    assert_eq!(restored.events(), engine.events());
}

#[test]
fn invalid_gifts_and_cancellation_leave_stock_untouched() {
    for (actor, recipient, lot, quantity) in [
        ("P", "P", "LOT_P_WOOD", 1),
        ("P", "N4", "LOT_P_WOOD", 1),
        ("N2", "N1", "LOT_P_WOOD", 1),
        ("P", "N1", "LOT_P_WOOD", 0),
        ("P", "N1", "LOT_P_WOOD", 4),
        ("P", "NO_ACTOR", "LOT_P_WOOD", 1),
    ] {
        let mut engine = engine();
        let before = engine.world().clone();
        let result = resolve(&mut engine, offer("BAD", actor, recipient, lot, quantity));
        assert_eq!(
            result.disposition,
            Disposition::RejectedBeforeAttempt,
            "{actor} -> {recipient}: {quantity}"
        );
        assert_eq!(engine.world(), &before);
    }
    for canceler in ["P", "N1"] {
        let mut engine = engine();
        let before = engine.world().clone();
        succeeded(&mut engine, offer("G", "P", "N1", "LOT_P_WOOD", 1));
        succeeded(&mut engine, cancel("C", canceler, "G"));
        assert!(matches!(
            engine.events().last().unwrap().kind,
            WorldEventKind::OfferCanceled { .. }
        ));
        assert_eq!(
            resolve(&mut engine, accept("A", "N1", "G")).disposition,
            Disposition::RejectedBeforeAttempt
        );
        assert_eq!(engine.world(), &before);
    }
}

#[test]
fn gift_rechecks_holder_at_acceptance_and_cannot_transfer_twice() {
    let mut engine = engine();
    succeeded(&mut engine, offer("G", "P", "N1", "LOT_P_WOOD", 3));
    succeeded(
        &mut engine,
        ProposedInteraction::transfer_possession(
            RequestId::new("OLD"),
            ActorId::new("P"),
            StockLotId::new("LOT_P_WOOD"),
            3,
            ActorId::new("N2"),
            SimMinute::new(0),
        ),
    );
    let before = engine.world().clone();
    assert_eq!(
        resolve(&mut engine, accept("A", "N1", "G")).disposition,
        Disposition::RejectedBeforeAttempt
    );
    let lot = engine
        .world()
        .stock_lot(&StockLotId::new("LOT_P_WOOD"))
        .unwrap();
    assert_eq!(lot.holder_id, EntityId::new("N2"));
    assert_eq!(lot.legal_owner_id, EntityId::new("P"));
    assert_eq!(
        resolve(&mut engine, offer("G2", "N2", "N1", "LOT_P_WOOD", 1)).disposition,
        Disposition::RejectedBeforeAttempt
    );
    assert_eq!(engine.world(), &before);
}

#[test]
fn taking_full_and_partial_stock_preserves_title_and_is_idempotent() {
    for quantity in [1, 3] {
        let mut engine = engine();
        let proposal = take("TAKE", "N1", "P", "LOT_P_WOOD", quantity);
        succeeded(&mut engine, proposal.clone());
        assert!(matches!(
            engine.events().last().unwrap().kind,
            WorldEventKind::PossessionTaken { .. }
        ));
        let wood = ResourceId::new("wood");
        assert_eq!(engine.world().total_quantity(&wood), Some(12));
        let held: Vec<_> = engine
            .world()
            .stock_lots()
            .values()
            .filter(|lot| {
                lot.resource == wood
                    && lot.holder_id == EntityId::new("N1")
                    && lot.legal_owner_id == EntityId::new("P")
            })
            .collect();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].quantity, quantity);
        assert_eq!(
            engine
                .world()
                .stock_lots()
                .values()
                .filter(|lot| lot.resource == wood && lot.legal_owner_id == EntityId::new("P"))
                .map(|lot| lot.quantity)
                .sum::<u64>(),
            3
        );
        let before = engine.world().clone();
        let events = engine.events().to_vec();
        resolve(&mut engine, proposal);
        assert_eq!(engine.world(), &before);
        assert_eq!(engine.events(), events);
    }
}

#[test]
fn invalid_takes_leave_no_partial_effects() {
    for (actor, holder, lot, quantity) in [
        ("N1", "P", "LOT_P_WOOD", 0),
        ("N1", "P", "LOT_P_WOOD", 4),
        ("N1", "N2", "LOT_P_WOOD", 1),
        ("N4", "P", "LOT_P_WOOD", 1),
        ("P", "P", "LOT_P_WOOD", 1),
    ] {
        let mut engine = engine();
        let before = engine.world().clone();
        let result = resolve(&mut engine, take("T", actor, holder, lot, quantity));
        assert_eq!(result.disposition, Disposition::RejectedBeforeAttempt);
        assert_eq!(engine.world(), &before);
    }
}

#[test]
fn split_does_not_overwrite_existing_entity_id() {
    let mut fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scenarios/old_crossing/fixture.v0.json"
    ))
    .unwrap();
    fixture["stock_lots"][1]["id"] = json!("LOT_M1_0000000000000000");
    let mut engine = Engine::new(Fixture::from_json_str(&fixture.to_string()).unwrap()).unwrap();
    let occupied = engine
        .world()
        .stock_lot(&StockLotId::new("LOT_M1_0000000000000000"))
        .unwrap()
        .clone();
    succeeded(&mut engine, take("T", "N1", "P", "LOT_P_WOOD", 1));
    assert_eq!(engine.world().stock_lot(&occupied.id), Some(&occupied));
    assert_eq!(
        engine.world().total_quantity(&ResourceId::new("wood")),
        Some(12)
    );
    assert_eq!(
        engine.world().total_quantity(&ResourceId::new("coin")),
        Some(56)
    );
}

#[test]
fn builder_receives_six_owned_wood_without_creating_resources() {
    let engine = funded_builder();
    let wood = ResourceId::new("wood");
    assert_eq!(
        engine
            .world()
            .stock_lots()
            .values()
            .filter(|lot| lot.resource == wood
                && lot.holder_id == EntityId::new("N1")
                && lot.legal_owner_id == EntityId::new("N1"))
            .map(|lot| lot.quantity)
            .sum::<u64>(),
        6
    );
    assert_eq!(engine.world().total_quantity(&wood), Some(12));
    assert_eq!(
        engine.world().total_quantity(&ResourceId::new("coin")),
        Some(56)
    );
}

#[test]
fn restored_history_accepts_later_transfers_of_the_same_lot() {
    let mut engine = engine();
    gift(&mut engine, "FIRST", "P", "N1", "LOT_P_WOOD", 3);
    gift(&mut engine, "SECOND", "N1", "N2", "LOT_P_WOOD", 3);
    let lot = engine
        .world()
        .stock_lot(&StockLotId::new("LOT_P_WOOD"))
        .unwrap();
    assert_eq!(lot.quantity, 3);
    assert_eq!(lot.holder_id, EntityId::new("N2"));
    assert_eq!(lot.legal_owner_id, EntityId::new("N2"));
    let encoded = encode_snapshot(&engine).unwrap();
    let restored = decode_snapshot(&encoded)
        .expect("historical transfers remain valid after ownership changes");
    assert_eq!(restored.world(), engine.world());
    assert_eq!(restored.events(), engine.events());
    assert_eq!(encode_snapshot(&restored).unwrap(), encoded);

    let mut forged: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    forged["world_facts"]["stock_lots"]["LOT_P_WOOD"]["holder_id"] = json!("N3");
    assert!(matches!(
        decode_snapshot(&forged.to_string()),
        Err(lwe_sim::persistence::SnapshotError::EngineRestore(cause)) if cause == "InvalidEventLog"
    ));
}
