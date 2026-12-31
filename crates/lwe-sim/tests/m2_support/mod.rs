#![allow(dead_code)]

use lwe_sim::engine::{Disposition, Engine, OperationResolution, SubmitOutcome};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{ActorId, ProposedInteraction, RequestId, StockLotId};
use lwe_sim::runtime::SimMinute;

pub fn engine() -> Engine {
    Engine::new(load_old_crossing_v0().expect("valid fixture")).expect("valid world")
}

pub fn resolve(engine: &mut Engine, proposal: ProposedInteraction) -> OperationResolution {
    let SubmitOutcome::Resolved(result) = engine.submit(proposal).expect("domain response") else {
        panic!("same-minute input must resolve");
    };
    result
}

pub fn succeeded(engine: &mut Engine, proposal: ProposedInteraction) {
    assert_eq!(
        resolve(engine, proposal).disposition,
        Disposition::Succeeded
    );
}

pub fn offer(
    id: &str,
    giver: &str,
    recipient: &str,
    lot: &str,
    quantity: u64,
) -> ProposedInteraction {
    ProposedInteraction::offer_gift(
        RequestId::new(id),
        ActorId::new(giver),
        ActorId::new(recipient),
        StockLotId::new(lot),
        quantity,
        SimMinute::new(0),
    )
}

pub fn accept(id: &str, actor: &str, offer_id: &str) -> ProposedInteraction {
    ProposedInteraction::accept_offer(
        RequestId::new(id),
        ActorId::new(actor),
        RequestId::new(offer_id),
        SimMinute::new(0),
    )
}

pub fn cancel(id: &str, actor: &str, offer_id: &str) -> ProposedInteraction {
    ProposedInteraction::cancel_offer(
        RequestId::new(id),
        ActorId::new(actor),
        RequestId::new(offer_id),
        SimMinute::new(0),
    )
}

pub fn take(id: &str, actor: &str, holder: &str, lot: &str, quantity: u64) -> ProposedInteraction {
    ProposedInteraction::take_possession(
        RequestId::new(id),
        ActorId::new(actor),
        ActorId::new(holder),
        StockLotId::new(lot),
        quantity,
        SimMinute::new(0),
    )
}

pub fn gift(engine: &mut Engine, id: &str, giver: &str, recipient: &str, lot: &str, quantity: u64) {
    succeeded(engine, offer(id, giver, recipient, lot, quantity));
    succeeded(engine, accept(&format!("{id}_ACCEPT"), recipient, id));
}

pub fn funded_builder() -> Engine {
    let mut engine = engine();
    gift(&mut engine, "G_N3", "N3", "N1", "LOT_N3_WOOD", 1);
    gift(&mut engine, "G_P", "P", "N1", "LOT_P_WOOD", 3);
    engine
}
