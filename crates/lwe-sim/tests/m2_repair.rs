mod m2_support;

use lwe_sim::engine::{Disposition, Engine, RepairStatus, SubmitOutcome, WorldEventKind};
use lwe_sim::model::{
    ActorId, LocationId, Position, ProposedInteraction, RequestId, ResourceId, RouteId, StockLotId,
    StructureId,
};
use lwe_sim::runtime::SimMinute;
use m2_support::{engine, funded_builder, resolve};

fn repair_request(e: &Engine, id: &str, actor: &str) -> ProposedInteraction {
    ProposedInteraction::start_repair(
        RequestId::new(id),
        ActorId::new(actor),
        StructureId::new("BRIDGE"),
        e.now(),
    )
}

fn start(e: &mut Engine, id: &str, actor: &str) -> SubmitOutcome {
    let proposal = repair_request(e, id, actor);
    e.submit(proposal).unwrap()
}

fn scheduled(outcome: SubmitOutcome) {
    assert!(matches!(outcome, SubmitOutcome::Scheduled { .. }));
}

fn rejected(outcome: SubmitOutcome) {
    assert!(
        matches!(outcome, SubmitOutcome::Resolved(r) if r.disposition == Disposition::RejectedBeforeAttempt)
    );
}

fn advance(e: &mut Engine, minute: u64) {
    e.advance_to(SimMinute::new(minute)).unwrap();
}

fn condition(e: &Engine) -> u16 {
    e.world()
        .structure_condition(&StructureId::new("BRIDGE"))
        .unwrap()
        .0
}

fn wood(e: &Engine) -> u64 {
    e.world().total_quantity(&ResourceId::new("wood")).unwrap()
}

fn held_wood(e: &Engine, actor: &str) -> u64 {
    e.world()
        .stock_lots()
        .values()
        .filter(|l| {
            l.resource == ResourceId::new("wood") && l.holder_id == ActorId::new(actor).entity_id()
        })
        .map(|l| l.quantity)
        .sum()
}

fn status(e: &Engine) -> RepairStatus {
    e.repair(&StructureId::new("BRIDGE"))
        .unwrap()
        .status
        .clone()
}

fn event_count(e: &Engine, kind: &str) -> usize {
    e.events()
        .iter()
        .filter(|event| match kind {
            "repair_checkpoint" => matches!(event.kind, WorldEventKind::RepairCheckpoint { .. }),
            "repair_stage_completed" => {
                matches!(event.kind, WorldEventKind::RepairStageCompleted { .. })
            }
            "repair_interrupted" => matches!(event.kind, WorldEventKind::RepairInterrupted { .. }),
            _ => panic!("unknown event kind"),
        })
        .count()
}

fn gift(e: &mut Engine, id: &str, giver: &str, recipient: &str, lot: &str, quantity: u64) {
    m2_support::gift(e, id, giver, recipient, lot, quantity);
}

fn transfer(e: &mut Engine, id: &str, from: &str, to: &str, lot: &str, quantity: u64) {
    let p = ProposedInteraction::transfer_possession(
        RequestId::new(id),
        ActorId::new(from),
        StockLotId::new(lot),
        quantity,
        ActorId::new(to),
        e.now(),
    );
    assert_eq!(resolve(e, p).disposition, Disposition::Succeeded);
}

fn permission(e: &mut Engine, id: &str, owner: &str, holder: &str, lot: &str, grant: bool) {
    let args = (
        RequestId::new(id),
        ActorId::new(owner),
        ActorId::new(holder),
        StockLotId::new(lot),
        e.now(),
    );
    let p = if grant {
        ProposedInteraction::grant_consumption(args.0, args.1, args.2, args.3, args.4)
    } else {
        ProposedInteraction::revoke_consumption(args.0, args.1, args.2, args.3, args.4)
    };
    assert_eq!(resolve(e, p).disposition, Disposition::Succeeded);
}

fn replay(e: &mut Engine, request: &ProposedInteraction) -> SubmitOutcome {
    e.submit(request.clone()).unwrap()
}

fn terminal(outcome: SubmitOutcome, disposition: Disposition) {
    assert!(matches!(outcome, SubmitOutcome::Resolved(r) if r.disposition == disposition));
}

#[test]
fn two_stages_spend_at_each_checkpoint_and_unlock_real_travel() {
    let mut e = funded_builder();
    assert_eq!((condition(&e), held_wood(&e, "N1"), wood(&e)), (40, 6, 12));
    let first = repair_request(&e, "S1", "N1");
    scheduled(e.submit(first.clone()).unwrap());
    assert_eq!(status(&e), RepairStatus::Scheduled);
    advance(&mut e, 59);
    assert_eq!((condition(&e), wood(&e)), (40, 12));
    for (minute, expected, remaining) in [(60, 45, 11), (120, 50, 10), (180, 55, 9), (240, 60, 9)] {
        advance(&mut e, minute);
        assert_eq!((condition(&e), wood(&e)), (expected, remaining));
        if minute == 120 {
            scheduled(replay(&mut e, &first));
        }
    }
    assert_eq!(event_count(&e, "repair_checkpoint"), 4);
    assert_eq!(event_count(&e, "repair_stage_completed"), 1);
    assert_eq!(status(&e), RepairStatus::Completed);
    terminal(replay(&mut e, &first), Disposition::Succeeded);
    let travel = |id: &str, minute| {
        ProposedInteraction::begin_travel(
            RequestId::new(id),
            ActorId::new("N3"),
            RouteId::new("ROUTE_AB"),
            SimMinute::new(minute),
        )
    };
    assert_eq!(
        resolve(&mut e, travel("CLOSED", 240)).disposition,
        Disposition::RejectedBeforeAttempt
    );
    let second = repair_request(&e, "S2", "N1");
    scheduled(e.submit(second.clone()).unwrap());
    for (minute, expected, remaining) in [(300, 65, 8), (360, 70, 7), (420, 75, 6), (480, 80, 6)] {
        advance(&mut e, minute);
        assert_eq!((condition(&e), wood(&e)), (expected, remaining));
    }
    assert_eq!(event_count(&e, "repair_checkpoint"), 8);
    assert_eq!(event_count(&e, "repair_stage_completed"), 2);
    assert_eq!(event_count(&e, "repair_interrupted"), 0);
    terminal(replay(&mut e, &second), Disposition::Succeeded);
    rejected(start(&mut e, "EXTRA", "N1"));
    assert_eq!(
        resolve(&mut e, travel("OPEN", 480)).disposition,
        Disposition::Succeeded
    );
    assert!(
        matches!(e.world().actor(&ActorId::new("N3")).unwrap().position, Position::InTransit {arrival_minute, ..} if arrival_minute == SimMinute::new(510))
    );
    advance(&mut e, 510);
    assert_eq!(
        e.world().actor(&ActorId::new("N3")).unwrap().position,
        Position::AtLocation(LocationId::new("B"))
    );
}

#[test]
fn material_loss_pauses_and_resume_preserves_completed_checkpoints() {
    let mut e = funded_builder();
    let original = repair_request(&e, "START", "N1");
    scheduled(e.submit(original.clone()).unwrap());
    advance(&mut e, 120);
    assert_eq!((condition(&e), wood(&e)), (50, 10));
    // Move all remaining personally held wood out of reach, using real taking attempts.
    let lots: Vec<_> = e
        .world()
        .stock_lots()
        .values()
        .filter(|l| {
            l.resource == ResourceId::new("wood")
                && l.holder_id == ActorId::new("N1").entity_id()
                && l.quantity > 0
        })
        .map(|l| (l.id.as_str().to_owned(), l.quantity))
        .collect();
    for (i, (lot, qty)) in lots.iter().enumerate() {
        let mut p = m2_support::take(&format!("OUT{i}"), "N3", "N1", lot, *qty);
        p.submitted_at_minute = e.now();
        assert_eq!(resolve(&mut e, p).disposition, Disposition::Succeeded);
    }
    assert_eq!(held_wood(&e, "N1"), 0);
    assert_eq!(event_count(&e, "repair_interrupted"), 1);
    assert_eq!(status(&e), RepairStatus::Interrupted);
    terminal(replay(&mut e, &original), Disposition::Interrupted);
    advance(&mut e, 240);
    assert_eq!((condition(&e), wood(&e)), (50, 10));
    assert_eq!(event_count(&e, "repair_checkpoint"), 2);
    rejected(start(&mut e, "NO_STOCK", "N1"));
    // Return one unit for the remaining paid checkpoint.
    let lot = e
        .world()
        .stock_lots()
        .values()
        .find(|l| {
            l.resource == ResourceId::new("wood")
                && l.holder_id == ActorId::new("N3").entity_id()
                && l.quantity > 0
        })
        .unwrap()
        .id
        .as_str()
        .to_owned();
    let mut returned = m2_support::take("RETURN", "N1", "N3", &lot, 1);
    returned.submitted_at_minute = e.now();
    assert_eq!(
        resolve(&mut e, returned).disposition,
        Disposition::Succeeded
    );
    scheduled(start(&mut e, "RESUME", "N1"));
    assert_eq!(status(&e), RepairStatus::Scheduled);
    advance(&mut e, 300);
    assert_eq!((condition(&e), wood(&e)), (55, 9));
    advance(&mut e, 360);
    assert_eq!((condition(&e), wood(&e)), (60, 9));
    assert_eq!(event_count(&e, "repair_checkpoint"), 4);
    terminal(replay(&mut e, &original), Disposition::Interrupted);
}

#[test]
fn leaving_worker_interrupts_before_due() {
    let mut e = funded_builder();
    scheduled(start(&mut e, "START", "N1"));
    advance(&mut e, 120);
    let p = ProposedInteraction::begin_travel(
        RequestId::new("LEAVE"),
        ActorId::new("N1"),
        RouteId::new("ROUTE_AF"),
        e.now(),
    );
    assert_eq!(resolve(&mut e, p).disposition, Disposition::Succeeded);
    assert_eq!(event_count(&e, "repair_interrupted"), 1);
    assert_eq!(status(&e), RepairStatus::Interrupted);
    advance(&mut e, 300);
    assert_eq!((condition(&e), wood(&e)), (50, 10));
}

#[test]
fn revoke_and_regrant_does_not_revive_generation_or_interrupt_unrelated_work() {
    let mut e = engine();
    transfer(&mut e, "LOAN", "N3", "N1", "LOT_N3_WOOD", 1);
    transfer(&mut e, "OTHER", "P", "N2", "LOT_P_WOOD", 3);
    permission(&mut e, "GRANT", "N3", "N1", "LOT_N3_WOOD", true);
    permission(&mut e, "OTHER_GRANT", "P", "N2", "LOT_P_WOOD", true);
    let original = repair_request(&e, "START", "N1");
    scheduled(e.submit(original.clone()).unwrap());
    permission(&mut e, "OTHER_REVOKE", "P", "N2", "LOT_P_WOOD", false);
    assert_eq!(event_count(&e, "repair_interrupted"), 0);
    advance(&mut e, 30);
    permission(&mut e, "REVOKE", "N3", "N1", "LOT_N3_WOOD", false);
    assert_eq!(event_count(&e, "repair_interrupted"), 1);
    assert_eq!(status(&e), RepairStatus::Interrupted);
    permission(&mut e, "REGRANT", "N3", "N1", "LOT_N3_WOOD", true);
    terminal(replay(&mut e, &original), Disposition::Interrupted);
    let generation = e.repair(&StructureId::new("BRIDGE")).unwrap().generation;
    scheduled(start(&mut e, "RESUME", "N1"));
    assert_ne!(
        e.repair(&StructureId::new("BRIDGE")).unwrap().generation,
        generation
    );
    advance(&mut e, 60);
    assert_eq!((condition(&e), wood(&e)), (40, 12));
    assert_eq!(event_count(&e, "repair_checkpoint"), 0);
    assert_eq!(event_count(&e, "repair_interrupted"), 1);
    terminal(replay(&mut e, &original), Disposition::Interrupted);
    assert_eq!(status(&e), RepairStatus::Scheduled);
    advance(&mut e, 90);
    assert_eq!((condition(&e), wood(&e)), (45, 11));
}

#[test]
fn two_funded_workers_cannot_apply_one_stage_twice() {
    let mut e = funded_builder();
    let lot = e
        .world()
        .stock_lots()
        .values()
        .find(|l| {
            l.resource == ResourceId::new("wood")
                && l.holder_id == ActorId::new("N1").entity_id()
                && l.quantity >= 3
        })
        .unwrap()
        .id
        .as_str()
        .to_owned();
    gift(&mut e, "FUND_OTHER", "N1", "N3", &lot, 3);
    assert_eq!((held_wood(&e, "N1"), held_wood(&e, "N3")), (3, 3));
    scheduled(start(&mut e, "FIRST", "N1"));
    rejected(start(&mut e, "SECOND", "N3"));
    advance(&mut e, 240);
    assert_eq!((condition(&e), wood(&e)), (60, 9));
    assert_eq!(event_count(&e, "repair_checkpoint"), 4);
    assert_eq!(event_count(&e, "repair_stage_completed"), 1);
}

#[test]
fn repair_requires_time_for_entire_stage() {
    let mut e = funded_builder();
    advance(&mut e, u64::MAX - 60);
    rejected(start(&mut e, "TOO_LATE", "N1"));
    advance(&mut e, u64::MAX);
    assert_eq!((condition(&e), wood(&e), held_wood(&e, "N1")), (40, 12, 6));
    assert_eq!(event_count(&e, "repair_checkpoint"), 0);
    assert_eq!(event_count(&e, "repair_stage_completed"), 0);
    assert_eq!(event_count(&e, "repair_interrupted"), 0);

    let mut e = funded_builder();
    advance(&mut e, u64::MAX - 240);
    let request = repair_request(&e, "EXACT", "N1");
    scheduled(e.submit(request.clone()).unwrap());
    advance(&mut e, u64::MAX);
    assert_eq!((condition(&e), wood(&e), held_wood(&e, "N1")), (60, 9, 3));
    assert_eq!(event_count(&e, "repair_checkpoint"), 4);
    assert_eq!(event_count(&e, "repair_stage_completed"), 1);
    terminal(replay(&mut e, &request), Disposition::Succeeded);
}

fn interrupted_with_two_checkpoints() -> Engine {
    let mut e = funded_builder();
    scheduled(start(&mut e, "START", "N1"));
    advance(&mut e, 120);
    for (id, route, arrival) in [("OUT", "ROUTE_AF", 240), ("BACK", "ROUTE_AF", 360)] {
        let p = ProposedInteraction::begin_travel(
            RequestId::new(id),
            ActorId::new("N1"),
            RouteId::new(route),
            e.now(),
        );
        assert_eq!(resolve(&mut e, p).disposition, Disposition::Succeeded);
        advance(&mut e, arrival);
    }
    assert_eq!(status(&e), RepairStatus::Interrupted);
    e
}

#[test]
fn resume_requires_time_only_for_remaining_checkpoints() {
    let mut late = interrupted_with_two_checkpoints();
    advance(&mut late, u64::MAX - 119);
    rejected(start(&mut late, "LATE", "N1"));
    advance(&mut late, u64::MAX);
    assert_eq!((condition(&late), wood(&late)), (50, 10));
    assert_eq!(event_count(&late, "repair_checkpoint"), 2);

    let mut exact = interrupted_with_two_checkpoints();
    advance(&mut exact, u64::MAX - 120);
    scheduled(start(&mut exact, "EXACT", "N1"));
    advance(&mut exact, u64::MAX);
    assert_eq!((condition(&exact), wood(&exact)), (60, 9));
    assert_eq!(event_count(&exact, "repair_checkpoint"), 4);
}
