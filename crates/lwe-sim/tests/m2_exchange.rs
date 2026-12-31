mod m2_support;

use lwe_sim::engine::{Disposition, Engine, EngineError, WorldEventKind};
use lwe_sim::model::{
    ActorId, EntityId, ProposedInteraction, RequestId, ResourceId, RouteId, SaleTerms, StockLotId,
};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;
use m2_support::{accept, cancel, engine, resolve, succeeded, take};

fn sale(id: &str, buyer: &str, quantity: u64, payment: &str, price: u64) -> ProposedInteraction {
    ProposedInteraction::offer_sale(
        RequestId::new(id),
        ActorId::new("N2"),
        SaleTerms {
            recipient_id: ActorId::new(buyer),
            lot_id: StockLotId::new("LOT_N2_GRAIN"),
            quantity,
            payment_lot_id: StockLotId::new(payment),
            payment_quantity: price,
        },
        SimMinute::new(0),
    )
}

fn amount(engine: &Engine, resource: &str, holder: &str, owner: &str) -> u64 {
    engine
        .world()
        .stock_lots()
        .values()
        .filter(|lot| {
            lot.resource == ResourceId::new(resource)
                && lot.holder_id == EntityId::new(holder)
                && lot.legal_owner_id == EntityId::new(owner)
        })
        .map(|lot| lot.quantity)
        .sum()
}

fn conserved(engine: &Engine) {
    for (resource, expected) in [("grain", 11), ("coin", 56)] {
        assert_eq!(
            engine.world().total_quantity(&ResourceId::new(resource)),
            Some(expected)
        );
    }
}

#[test]
fn competing_buyers_settle_once_in_submission_order() {
    for (first, second) in [("N1", "P"), ("P", "N1")] {
        let mut engine = engine();
        let payment = |buyer| {
            if buyer == "N1" {
                "LOT_N1_COIN"
            } else {
                "LOT_P_COIN"
            }
        };
        let before = engine.world().clone();
        succeeded(&mut engine, sale("O1", first, 8, payment(first), 3));
        succeeded(&mut engine, sale("O2", second, 8, payment(second), 3));
        assert_eq!(engine.world(), &before);
        let WorldEventKind::SaleOffered { terms } = &engine.events().last().unwrap().kind else {
            panic!("expected sale offer");
        };
        assert_eq!(terms.recipient_id, ActorId::new(second));
        assert_eq!(terms.lot_id, StockLotId::new("LOT_N2_GRAIN"));
        assert_eq!(terms.quantity, 8);
        assert_eq!(terms.payment_lot_id, StockLotId::new(payment(second)));
        assert_eq!(terms.payment_quantity, 3);
        let mut engine = decode_snapshot(&encode_snapshot(&engine).unwrap()).unwrap();
        let accepted = accept("A1", first, "O1");
        succeeded(&mut engine, accepted.clone());
        let after = engine.world().clone();
        let events = engine.events().to_vec();
        resolve(&mut engine, accepted);
        assert_eq!(engine.world(), &after);
        assert_eq!(engine.events(), events);
        assert_ne!(
            resolve(&mut engine, accept("A2", second, "O2")).disposition,
            Disposition::Succeeded
        );
        assert_ne!(
            resolve(&mut engine, accept("A3", first, "O1")).disposition,
            Disposition::Succeeded
        );
        assert_eq!(engine.world(), &after);
        assert_eq!(
            engine.submit(accept("A1", second, "O2")),
            Err(EngineError::RequestIdConflict)
        );
        assert_eq!(engine.world(), &after);
        assert_eq!(engine.events(), events);
        let offered = engine
            .events()
            .iter()
            .filter(|e| matches!(e.kind, WorldEventKind::SaleOffered { .. }))
            .count();
        let settled = engine
            .events()
            .iter()
            .filter(|e| matches!(e.kind, WorldEventKind::SaleAccepted { .. }))
            .count();
        assert_eq!((offered, settled), (2, 1));
        assert_eq!(amount(&engine, "grain", first, first), 8);
        assert_eq!(amount(&engine, "grain", second, second), 0);
        assert_eq!(amount(&engine, "grain", "N2", "N2"), 0);
        assert_eq!(amount(&engine, "coin", "N2", "N2"), 15);
        assert_eq!(
            amount(&engine, "coin", "N1", "N1"),
            if first == "N1" { 1 } else { 4 }
        );
        assert_eq!(
            amount(&engine, "coin", "P", "P"),
            if first == "P" { 7 } else { 10 }
        );
        conserved(&engine);
        let restored = decode_snapshot(&encode_snapshot(&engine).unwrap()).unwrap();
        assert_eq!(restored.world(), engine.world());
        assert_eq!(restored.events(), engine.events());
    }
}

#[test]
fn declined_or_canceled_sale_does_not_move_assets() {
    for actor in ["N1", "N2"] {
        let mut engine = engine();
        let before = engine.world().clone();
        succeeded(&mut engine, sale("O", "N1", 2, "LOT_N1_COIN", 2));
        succeeded(&mut engine, cancel("C", actor, "O"));
        assert_ne!(
            resolve(&mut engine, accept("A", "N1", "O")).disposition,
            Disposition::Succeeded
        );
        assert_eq!(engine.world(), &before);
        conserved(&engine);
    }
}

#[test]
fn payment_is_rechecked_before_either_leg_moves() {
    for invalidate in ["holder", "spent", "contact"] {
        let mut engine = engine();
        succeeded(&mut engine, sale("O", "N1", 2, "LOT_N1_COIN", 3));
        match invalidate {
            "holder" => succeeded(&mut engine, take("T", "P", "N1", "LOT_N1_COIN", 4)),
            "spent" => succeeded(
                &mut engine,
                ProposedInteraction::transfer_possession(
                    RequestId::new("T"),
                    ActorId::new("N1"),
                    StockLotId::new("LOT_N1_COIN"),
                    2,
                    ActorId::new("P"),
                    SimMinute::new(0),
                ),
            ),
            "contact" => {
                succeeded(
                    &mut engine,
                    ProposedInteraction::begin_travel(
                        RequestId::new("T"),
                        ActorId::new("N1"),
                        RouteId::new("ROUTE_AF"),
                        SimMinute::new(0),
                    ),
                );
                engine.advance_to(SimMinute::new(120)).unwrap();
            }
            _ => unreachable!(),
        }
        let before = engine.world().clone();
        let proposal = ProposedInteraction::accept_offer(
            RequestId::new("A"),
            ActorId::new("N1"),
            RequestId::new("O"),
            engine.now(),
        );
        assert_ne!(
            resolve(&mut engine, proposal).disposition,
            Disposition::Succeeded,
            "{invalidate}"
        );
        assert_eq!(engine.world(), &before);
        conserved(&engine);
    }
}

#[test]
fn invalid_quantities_and_overlapping_legs_do_not_exchange() {
    for (quantity, payment, price) in [
        (0, "LOT_N1_COIN", 1),
        (1, "LOT_N1_COIN", 0),
        (1, "LOT_N2_GRAIN", 1),
        (1, "LOT_N1_COIN", 5),
    ] {
        let mut engine = engine();
        let before = engine.world().clone();
        assert_eq!(
            resolve(&mut engine, sale("O", "N1", quantity, payment, price)).disposition,
            Disposition::RejectedBeforeAttempt
        );
        assert_eq!(engine.world(), &before);
    }
}

#[test]
fn partial_sale_splits_both_legs_without_duplicate_ids() {
    let mut engine = engine();
    succeeded(&mut engine, sale("O", "N1", 2, "LOT_N1_COIN", 2));
    succeeded(&mut engine, accept("A", "N1", "O"));
    assert_eq!(amount(&engine, "grain", "N1", "N1"), 2);
    assert_eq!(amount(&engine, "grain", "N2", "N2"), 6);
    assert_eq!(amount(&engine, "coin", "N2", "N2"), 14);
    assert_eq!(amount(&engine, "coin", "N1", "N1"), 2);
    let received_grain: Vec<_> = engine
        .world()
        .stock_lots()
        .values()
        .filter(|l| l.resource == ResourceId::new("grain") && l.holder_id == EntityId::new("N1"))
        .collect();
    let received_coin: Vec<_> = engine
        .world()
        .stock_lots()
        .values()
        .filter(|l| {
            l.resource == ResourceId::new("coin")
                && l.holder_id == EntityId::new("N2")
                && l.id != StockLotId::new("LOT_N2_COIN")
        })
        .collect();
    assert_eq!(received_grain.len(), 1);
    assert_eq!(received_coin.len(), 1);
    assert_ne!(received_grain[0].id, received_coin[0].id);
    let WorldEventKind::SaleAccepted {
        offer_id,
        goods_lot_id,
        payment_lot_id,
    } = &engine.events().last().unwrap().kind
    else {
        panic!("expected sale settlement")
    };
    assert_eq!(offer_id, &RequestId::new("O"));
    assert_eq!(goods_lot_id.as_ref(), Some(&received_grain[0].id));
    assert_eq!(payment_lot_id.as_ref(), Some(&received_coin[0].id));
    assert_eq!(
        engine
            .events()
            .iter()
            .filter(|e| matches!(e.kind, WorldEventKind::SaleAccepted { .. }))
            .count(),
        1
    );

    conserved(&engine);
}

#[test]
fn sale_during_repair_rechecks_only_required_stock() {
    use lwe_sim::engine::{RepairStatus, SubmitOutcome};
    use lwe_sim::model::StructureId;
    for (lot, price, expected) in [
        ("LOT_N1_WOOD", 1, RepairStatus::Interrupted),
        ("LOT_P_WOOD", 1, RepairStatus::Scheduled),
        ("LOT_N1_WOOD", 99, RepairStatus::Scheduled),
    ] {
        let mut engine = m2_support::funded_builder();
        let start = ProposedInteraction::start_repair(
            RequestId::new("S"),
            ActorId::new("N1"),
            StructureId::new("BRIDGE"),
            engine.now(),
        );
        assert!(matches!(
            engine.submit(start).unwrap(),
            SubmitOutcome::Scheduled { .. }
        ));
        let before = engine.world().clone();
        let proposal = ProposedInteraction::offer_sale(
            RequestId::new("O"),
            ActorId::new("N1"),
            SaleTerms {
                recipient_id: ActorId::new("N3"),
                lot_id: StockLotId::new(lot),
                quantity: 1,
                payment_lot_id: StockLotId::new("LOT_N3_COIN"),
                payment_quantity: price,
            },
            engine.now(),
        );
        let result = resolve(&mut engine, proposal);
        if price == 99 {
            assert_eq!(result.disposition, Disposition::RejectedBeforeAttempt);
            assert_eq!(engine.world(), &before);
        } else {
            assert_eq!(result.disposition, Disposition::Succeeded);
            succeeded(&mut engine, accept("A", "N3", "O"));
        }
        assert_eq!(
            engine.repair(&StructureId::new("BRIDGE")).unwrap().status,
            expected
        );
        assert_eq!(
            engine.world().total_quantity(&ResourceId::new("wood")),
            Some(12)
        );
        assert_eq!(
            engine.world().total_quantity(&ResourceId::new("coin")),
            Some(56)
        );
        let mut restored = decode_snapshot(&encode_snapshot(&engine).unwrap()).unwrap();
        restored.advance_to(SimMinute::new(240)).unwrap();
        assert_eq!(
            restored
                .world()
                .structure_condition(&StructureId::new("BRIDGE"))
                .unwrap()
                .0,
            if expected == RepairStatus::Interrupted {
                40
            } else {
                60
            }
        );
    }
}

#[test]
fn partial_sale_skips_unrelated_second_candidate_id() {
    let mut fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scenarios/old_crossing/fixture.v0.json"
    ))
    .unwrap();
    let unrelated = fixture["stock_lots"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|lot| lot["id"] == "LOT_N4_COIN")
        .unwrap();
    unrelated["id"] = serde_json::json!("LOT_M1_0000000000000001");
    let mut engine =
        Engine::new(lwe_sim::fixture::Fixture::from_json_str(&fixture.to_string()).unwrap())
            .unwrap();
    let occupied = engine
        .world()
        .stock_lot(&StockLotId::new("LOT_M1_0000000000000001"))
        .unwrap()
        .clone();
    succeeded(&mut engine, sale("O", "N1", 2, "LOT_N1_COIN", 2));
    succeeded(&mut engine, accept("A", "N1", "O"));
    let WorldEventKind::SaleAccepted {
        goods_lot_id,
        payment_lot_id,
        ..
    } = &engine.events().last().unwrap().kind
    else {
        panic!("expected settlement")
    };
    assert_eq!(
        goods_lot_id,
        &Some(StockLotId::new("LOT_M1_0000000000000000"))
    );
    assert_eq!(
        payment_lot_id,
        &Some(StockLotId::new("LOT_M1_0000000000000002"))
    );
    assert_eq!(engine.world().stock_lot(&occupied.id), Some(&occupied));
    assert_eq!(amount(&engine, "grain", "N1", "N1"), 2);
    assert_eq!(amount(&engine, "coin", "N1", "N1"), 2);
    conserved(&engine);
    let restored = decode_snapshot(&encode_snapshot(&engine).unwrap()).unwrap();
    assert_eq!(restored.world(), engine.world());
}
