use std::error::Error;
use std::process::ExitCode;

use lwe_sim::engine::{Disposition, Engine, SubmitOutcome, WorldEventKind};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{
    ActorId, LocationId, Position, ProposedInteraction, RequestId, ResourceId, RouteId, StockLotId,
    StructureId,
};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("m2_repair: {error}");
            ExitCode::FAILURE
        }
    }
}

fn resolved(
    engine: &mut Engine,
    proposal: ProposedInteraction,
) -> Result<Disposition, Box<dyn Error>> {
    match engine.submit(proposal)? {
        SubmitOutcome::Resolved(result) => Ok(result.disposition),
        other => Err(format!("ожидался немедленный результат, получено {other:?}").into()),
    }
}

fn gift(
    engine: &mut Engine,
    id: &str,
    giver: &str,
    lot: &str,
    quantity: u64,
) -> Result<(), Box<dyn Error>> {
    let offer = ProposedInteraction::offer_gift(
        RequestId::new(id),
        ActorId::new(giver),
        ActorId::new("N1"),
        StockLotId::new(lot),
        quantity,
        engine.now(),
    );
    assert_eq!(resolved(engine, offer)?, Disposition::Succeeded);
    let accept = ProposedInteraction::accept_offer(
        RequestId::new(format!("{id}_ACCEPT")),
        ActorId::new("N1"),
        RequestId::new(id),
        engine.now(),
    );
    assert_eq!(resolved(engine, accept)?, Disposition::Succeeded);
    Ok(())
}

#[derive(Debug, PartialEq)]
struct Facts {
    minute: u64,
    condition: u16,
    wood: u64,
    held_by_builder: u64,
    owned_by_builder: u64,
}

fn facts(engine: &Engine) -> Facts {
    let wood = ResourceId::new("wood");
    let builder = ActorId::new("N1").entity_id();
    let lots = engine
        .world()
        .stock_lots()
        .values()
        .filter(|lot| lot.resource == wood);
    let held_by_builder = lots
        .clone()
        .filter(|lot| lot.holder_id == builder)
        .map(|lot| lot.quantity)
        .sum();
    let owned_by_builder = lots
        .filter(|lot| lot.legal_owner_id == builder)
        .map(|lot| lot.quantity)
        .sum();
    Facts {
        minute: engine.now().value(),
        condition: engine
            .world()
            .structure_condition(&StructureId::new("BRIDGE"))
            .unwrap()
            .0,
        wood: engine.world().total_quantity(&wood).unwrap(),
        held_by_builder,
        owned_by_builder,
    }
}

fn show(engine: &Engine, label: &str, initial_wood: u64) {
    let f = facts(engine);
    println!(
        "{} мин | {label} | мост {} | дерева {} (расход {}) | у Руты {} (в собственности {})",
        f.minute,
        f.condition,
        f.wood,
        initial_wood - f.wood,
        f.held_by_builder,
        f.owned_by_builder
    );
}

fn advance(engine: &mut Engine, minute: u64) -> Result<(), Box<dyn Error>> {
    engine.advance_to(SimMinute::new(minute))?;
    Ok(())
}

fn start(engine: &mut Engine, id: &str) -> Result<ProposedInteraction, Box<dyn Error>> {
    let proposal = ProposedInteraction::start_repair(
        RequestId::new(id),
        ActorId::new("N1"),
        StructureId::new("BRIDGE"),
        engine.now(),
    );
    assert!(matches!(
        engine.submit(proposal.clone())?,
        SubmitOutcome::Scheduled { .. }
    ));
    Ok(proposal)
}

fn counts(engine: &Engine) -> (usize, usize, usize) {
    let mut checkpoints = 0;
    let mut stages = 0;
    let mut interruptions = 0;
    for event in engine.events() {
        match event.kind {
            WorldEventKind::RepairCheckpoint { .. } => checkpoints += 1,
            WorldEventKind::RepairStageCompleted { .. } => stages += 1,
            WorldEventKind::RepairInterrupted { .. } => interruptions += 1,
            _ => {}
        }
    }
    (checkpoints, stages, interruptions)
}

fn travel(engine: &mut Engine, id: &str) -> Result<Disposition, Box<dyn Error>> {
    let proposal = ProposedInteraction::begin_travel(
        RequestId::new(id),
        ActorId::new("N3"),
        RouteId::new("ROUTE_AB"),
        engine.now(),
    );
    match engine.submit(proposal)? {
        SubmitOutcome::Resolved(result) => {
            if result.disposition == Disposition::RejectedBeforeAttempt {
                assert_eq!(
                    result.diagnostic_cause.as_deref(),
                    Some("route_unavailable")
                );
            }
            Ok(result.disposition)
        }
        other => Err(format!("ожидался результат перехода, получено {other:?}").into()),
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut common = Engine::new(load_old_crossing_v0().map_err(|error| format!("{error:?}"))?)?;
    gift(&mut common, "G_N3", "N3", "LOT_N3_WOOD", 1)?;
    gift(&mut common, "G_P", "P", "LOT_P_WOOD", 3)?;
    let initial = facts(&common);
    assert_eq!(
        initial,
        Facts {
            minute: 0,
            condition: 40,
            wood: 12,
            held_by_builder: 6,
            owned_by_builder: 6
        }
    );
    let snapshot = encode_snapshot(&common)?;
    let mut interrupted = decode_snapshot(&snapshot)?;
    let mut completed = decode_snapshot(&snapshot)?;
    assert_eq!(facts(&interrupted), initial);
    assert_eq!(facts(&completed), initial);
    let initial_wood = initial.wood;
    println!("Общий снимок после даров N3 → N1 и P → N1");
    show(&common, "начало", initial_wood);

    println!("Ветка 1. Изъятие дерева");
    let original = start(&mut interrupted, "INT_START")?;
    advance(&mut interrupted, 120)?;
    assert_eq!(
        (
            facts(&interrupted).condition,
            facts(&interrupted).wood,
            counts(&interrupted)
        ),
        (50, 10, (2, 0, 0))
    );
    show(&interrupted, "две отметки", initial_wood);
    let builder = ActorId::new("N1").entity_id();
    let lots: Vec<_> = interrupted
        .world()
        .stock_lots()
        .values()
        .filter(|lot| {
            lot.resource == ResourceId::new("wood") && lot.holder_id == builder && lot.quantity > 0
        })
        .map(|lot| (lot.id.clone(), lot.quantity))
        .collect();
    for (index, (lot, quantity)) in lots.into_iter().enumerate() {
        let take = ProposedInteraction::take_possession(
            RequestId::new(format!("TAKE_{index}")),
            ActorId::new("N3"),
            ActorId::new("N1"),
            lot,
            quantity,
            interrupted.now(),
        );
        assert_eq!(resolved(&mut interrupted, take)?, Disposition::Succeeded);
    }
    assert_eq!(
        (
            facts(&interrupted).held_by_builder,
            facts(&interrupted).owned_by_builder
        ),
        (0, 4)
    );
    assert_eq!(counts(&interrupted), (2, 0, 1));
    assert_eq!(
        resolved(&mut interrupted, original)?,
        Disposition::Interrupted
    );
    show(&interrupted, "ремонт прерван", initial_wood);
    advance(&mut interrupted, 600)?;
    assert_eq!(
        (
            facts(&interrupted).condition,
            facts(&interrupted).wood,
            counts(&interrupted)
        ),
        (50, 10, (2, 0, 1))
    );
    assert_eq!(
        travel(&mut interrupted, "INT_CROSS")?,
        Disposition::RejectedBeforeAttempt
    );
    show(
        &interrupted,
        "старый срок прошёл, прямой путь закрыт",
        initial_wood,
    );

    println!("Ветка 2. Завершение двух стадий");
    assert_eq!(
        travel(&mut completed, "BEFORE")?,
        Disposition::RejectedBeforeAttempt
    );
    start(&mut completed, "STAGE_1")?;
    for checkpoint in 1..=4 {
        advance(&mut completed, checkpoint * 60)?;
        assert_eq!(counts(&completed).0, checkpoint as usize);
        show(&completed, &format!("отметка {checkpoint}/8"), initial_wood);
    }
    assert_eq!(
        (
            facts(&completed).condition,
            facts(&completed).wood,
            counts(&completed)
        ),
        (60, 9, (4, 1, 0))
    );
    assert_eq!(
        travel(&mut completed, "BETWEEN")?,
        Disposition::RejectedBeforeAttempt
    );
    start(&mut completed, "STAGE_2")?;
    for checkpoint in 5..=8 {
        advance(&mut completed, checkpoint * 60)?;
        assert_eq!(counts(&completed).0, checkpoint as usize);
        show(&completed, &format!("отметка {checkpoint}/8"), initial_wood);
    }
    assert_eq!(
        (
            facts(&completed).condition,
            facts(&completed).wood,
            counts(&completed)
        ),
        (80, 6, (8, 2, 0))
    );
    assert_eq!(travel(&mut completed, "AFTER")?, Disposition::Succeeded);
    let Position::InTransit {
        departure_minute,
        arrival_minute,
        ..
    } = completed
        .world()
        .actor(&ActorId::new("N3"))
        .unwrap()
        .position
    else {
        return Err("переход не начался".into());
    };
    assert_eq!(
        (departure_minute.value(), arrival_minute.value()),
        (480, 510)
    );
    println!(
        "Прямой путь открыт: {} мин, прибытие в {}",
        arrival_minute.value() - departure_minute.value(),
        arrival_minute.value()
    );
    advance(&mut completed, arrival_minute.value())?;
    assert_eq!(
        completed
            .world()
            .actor(&ActorId::new("N3"))
            .unwrap()
            .position,
        Position::AtLocation(LocationId::new("B"))
    );

    println!("Сводка");
    show(&interrupted, "прервано", initial_wood);
    show(&completed, "завершено, N3 прибыл в B", initial_wood);
    Ok(())
}
