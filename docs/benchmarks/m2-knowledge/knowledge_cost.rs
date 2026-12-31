//! Copy into crates/lwe-sim/examples/ only in an isolated revision archive.
use std::time::Instant;

use lwe_sim::engine::{Disposition, Engine, KnowledgeSource, SubmitOutcome, WorldEventKind};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{ActorId, ProposedInteraction, RequestId, StructureId};
use lwe_sim::persistence::encode_snapshot;
use lwe_sim::runtime::SimMinute;
use sha2::{Digest, Sha256};

fn sample(n: usize, future: bool) -> (u128, Vec<u8>) {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let world = engine.world().clone();
    let at = SimMinute::new(if future { 1 } else { 0 });
    let mut proposals: Vec<_> = (0..n)
        .map(|i| Some(ProposedInteraction::observe_structure(
            RequestId::new(format!("OBS-{i:08}")), ActorId::new("N1"),
            StructureId::new("BRIDGE"), at,
        )))
        .collect();
    let mut outcomes = Vec::with_capacity(n);
    let start = Instant::now();
    for proposal in &mut proposals {
        outcomes.push(engine.submit(proposal.take().unwrap()).unwrap());
    }
    engine.advance_to(SimMinute::new(1)).unwrap();
    let elapsed = start.elapsed().as_nanos();

    assert!(outcomes.iter().all(|outcome| if future {
        matches!(outcome, SubmitOutcome::Pending { .. })
    } else {
        matches!(outcome, SubmitOutcome::Resolved(r) if r.disposition == Disposition::Succeeded && r.event_ids.len() == 1)
    }));
    assert_eq!(engine.now(), SimMinute::new(1));
    assert_eq!(engine.world(), &world);
    assert_eq!(engine.input_trace().len(), n + 1);
    assert_eq!(engine.diagnostics().len(), n);
    for (i, diagnostic) in engine.diagnostics().iter().enumerate() {
        assert_eq!(diagnostic.request_id, RequestId::new(format!("OBS-{i:08}")));
        assert_eq!(diagnostic.disposition, Some(Disposition::Succeeded));
        assert!(diagnostic.diagnostic_cause.is_none());
    }
    assert_eq!(engine.events().len(), n);
    for (i, event) in engine.events().iter().enumerate() {
        assert_eq!(event.request_id, Some(RequestId::new(format!("OBS-{i:08}"))));
        assert_eq!(event.actor_id, Some(ActorId::new("N1")));
        assert!(matches!(&event.kind, WorldEventKind::StructureObserved { structure_id, condition: 40 } if structure_id == &StructureId::new("BRIDGE")));
    }
    let records = engine.knowledge_of(&ActorId::new("N1"));
    assert_eq!(records.len(), n);
    for record in records {
        assert_eq!(record.structure_id, StructureId::new("BRIDGE"));
        assert_eq!(record.condition, 40);
        assert_eq!(record.source, KnowledgeSource::DirectObservation);
        assert_eq!(record.observed_at, Some(at));
        assert_eq!(record.received_at, at);
    }
    for actor in ["N2", "N3", "N4", "N5", "N6"] {
        assert!(engine.knowledge_of(&ActorId::new(actor)).is_empty());
    }
    // Normalize JSON object key order, keeping every field and array order.
    let json: serde_json::Value = serde_json::from_str(&encode_snapshot(&engine).unwrap()).unwrap();
    (elapsed, serde_json::to_vec(&json).unwrap())
}

fn main() {
    for future in [false, true] {
        for n in [1_000, 2_000, 4_000] {
            let (_, reference) = sample(n, future);
            let mut raw = Vec::new();
            for _ in 0..5 {
                let (ns, snapshot) = sample(n, future);
                assert_eq!(snapshot, reference);
                raw.push(ns);
            }
            let mut sorted = raw.clone();
            sorted.sort_unstable();
            let digest = format!("{:x}", Sha256::digest(&reference));
            println!("mode={},n={n},records={n},events={n},trace={},now=1,world_unchanged=true,sha256={digest},raw_ns={raw:?},min_ns={},median_ns={},max_ns={}",
                if future { "scheduled" } else { "immediate" }, n + 1,
                sorted[0], sorted[2], sorted[4]);
        }
    }
}
