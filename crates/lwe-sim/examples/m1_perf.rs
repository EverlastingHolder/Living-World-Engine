//! Reproducible M1 before/after timing workloads. Run with a release profile.
//! Setup, fixture generation, assertions, and output are outside timed regions.

use std::time::{Duration, Instant};

use lwe_sim::bootstrap::{BootstrapMetadata, WorldBootstrap, WorldConfig};
use lwe_sim::engine::{Engine, SubmitOutcome};
use lwe_sim::model::{
    Actor, ActorId, ActorKind, ActorMetadata, EntityId, Location, LocationId, Position,
    ProposedInteraction, RequestId, ResourceId, Route, RouteId, StockLot, StockLotId, WorldState,
};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;
use sha2::{Digest, Sha256};

const REPS: usize = 7;
const ADVANCE_BATCH_CALLS: usize = 1_000;

fn bootstrap(actor_count: usize, with_lots: bool) -> WorldBootstrap {
    let location_a = LocationId::new("loc-a");
    let location_b = LocationId::new("loc-b");
    let locations = vec![
        Location {
            id: location_a.clone(),
            name: "A".into(),
        },
        Location {
            id: location_b.clone(),
            name: "B".into(),
        },
    ];
    let routes = vec![Route {
        id: RouteId::new("route-ab"),
        from: location_a.clone(),
        to: location_b,
        bidirectional: true,
        duration_minutes: SimMinute::new(10),
        requirement: None,
    }];
    let actors = (0..actor_count)
        .map(|index| Actor {
            id: ActorId::new(format!("actor-{index:08}")),
            name: format!("Actor {index}"),
            kind: ActorKind::Npc,
            position: Position::AtLocation(location_a.clone()),
            metadata: ActorMetadata {
                role_hint: "benchmark".into(),
                initial_interest_tags: Vec::new(),
                autonomous_decisions: false,
            },
        })
        .collect();
    let stock_lots = if with_lots {
        (0..actor_count)
            .map(|index| StockLot {
                id: StockLotId::new(format!("lot-{index:08}")),
                resource: ResourceId::new("wood"),
                quantity: 100,
                holder_id: EntityId::new(format!("actor-{index:08}")),
                legal_owner_id: EntityId::new(format!("actor-{index:08}")),
            })
            .collect()
    } else {
        Vec::new()
    };

    WorldBootstrap {
        world: WorldState::from_parts(locations, routes, Vec::new(), actors, stock_lots).unwrap(),
        config: WorldConfig {
            start_minute: SimMinute::new(0),
            baseline_law_mode: "baseline".into(),
            rng_algorithm_id: "splitmix64_v1".into(),
            rng_state_hex: "0000000000000001".into(),
            rng_draw_count: 0,
        },
        metadata: BootstrapMetadata::default(),
    }
}

fn median(samples: &[Duration]) -> u128 {
    let mut nanos = samples.iter().map(Duration::as_nanos).collect::<Vec<_>>();
    nanos.sort_unstable();
    nanos[nanos.len() / 2]
}

fn report(name: &str, size: usize, samples: &[Duration]) {
    let raw = samples
        .iter()
        .map(|sample| sample.as_nanos().to_string())
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "{name},size={size},median_ns={},raw_ns=[{raw}]",
        median(samples)
    );
}

fn snapshot_digest(snapshot: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(snapshot).unwrap();
    let mut canonical_value = value;
    if let serde_json::Value::Object(object) = &mut canonical_value {
        object.remove("schema_version");
        object.remove("engine_ruleset_version");
    }
    let canonical = serde_json::to_vec(&canonical_value).unwrap();
    format!("{:x}", Sha256::digest(canonical))
}

fn engine_snapshot_digest(engine: &Engine) -> String {
    snapshot_digest(&encode_snapshot(engine).unwrap())
}

fn run_handoff() {
    for size in [100, 1_000, 5_000] {
        let mut samples = Vec::new();
        for _ in 0..REPS {
            let mut engine = Engine::from_bootstrap(bootstrap(size, true)).unwrap();
            let proposal = ProposedInteraction::transfer_possession(
                RequestId::new("request-transfer"),
                ActorId::new("actor-00000000"),
                StockLotId::new("lot-00000000"),
                1,
                ActorId::new("actor-00000001"),
                SimMinute::new(0),
            );
            let started = Instant::now();
            let outcome = engine.submit(proposal).unwrap();
            samples.push(started.elapsed());

            assert!(matches!(outcome, SubmitOutcome::Resolved(_)));
            assert_eq!(
                engine
                    .world()
                    .stock_lot(&StockLotId::new("lot-00000000"))
                    .unwrap()
                    .quantity,
                99
            );
            if samples.len() == REPS {
                println!(
                    "handoff_correctness,size={size},actors={},lots={},events={},trace={},snapshot_sha256={}",
                    engine.world().actors().len(),
                    engine.world().stock_lots().len(),
                    engine.events().len(),
                    engine.input_trace().len(),
                    engine_snapshot_digest(&engine)
                );
            }
        }
        report("handoff_submit", size, &samples);
    }
}

fn run_advance_with_future_queue() {
    for size in [100, 1_000, 5_000] {
        let mut samples = Vec::new();
        for _ in 0..REPS {
            let mut engine = Engine::from_bootstrap(bootstrap(2, false)).unwrap();
            for index in 0..size {
                let proposal = ProposedInteraction::new(
                    RequestId::new(format!("future-{index:08}")),
                    ActorId::new("actor-00000000"),
                    Vec::new(),
                    Vec::new(),
                    Some("unsupported".into()),
                    None,
                    SimMinute::new(1),
                );
                assert!(matches!(
                    engine.submit(proposal).unwrap(),
                    SubmitOutcome::Pending { .. }
                ));
            }
            let trace_before = engine.input_trace().len();
            let started = Instant::now();
            engine.advance_to(SimMinute::new(0)).unwrap();
            samples.push(started.elapsed());
            assert_eq!(engine.input_trace().len(), trace_before + 1);
            assert!(engine.events().is_empty());
            if samples.len() == REPS {
                println!(
                    "queue_correctness,size={size},trace={},events={},now={},snapshot_sha256={}",
                    engine.input_trace().len(),
                    engine.events().len(),
                    engine.now().value(),
                    engine_snapshot_digest(&engine)
                );
            }
        }
        report("advance_clone_future_queue", size, &samples);
    }
}

fn run_advance_batch_only() {
    for size in [100, 1_000, 5_000] {
        let mut samples = Vec::new();
        for _ in 0..REPS {
            let mut engine = Engine::from_bootstrap(bootstrap(2, false)).unwrap();
            for index in 0..size {
                let proposal = ProposedInteraction::new(
                    RequestId::new(format!("future-{index:08}")),
                    ActorId::new("actor-00000000"),
                    Vec::new(),
                    Vec::new(),
                    Some("unsupported".into()),
                    None,
                    SimMinute::new(1),
                );
                assert!(matches!(
                    engine.submit(proposal).unwrap(),
                    SubmitOutcome::Pending { .. }
                ));
            }
            let trace_before = engine.input_trace().len();
            let started = Instant::now();
            for _ in 0..ADVANCE_BATCH_CALLS {
                engine.advance_to(SimMinute::new(0)).unwrap();
            }
            samples.push(started.elapsed());
            assert_eq!(
                engine.input_trace().len(),
                trace_before + ADVANCE_BATCH_CALLS
            );
            assert!(engine.events().is_empty());
            assert_eq!(engine.now(), SimMinute::new(0));
            if samples.len() == REPS {
                println!(
                    "advance_batch_correctness,size={size},calls={ADVANCE_BATCH_CALLS},trace={},events={},now={},snapshot_sha256={}",
                    engine.input_trace().len(),
                    engine.events().len(),
                    engine.now().value(),
                    engine_snapshot_digest(&engine)
                );
            }
        }
        let batch_median = median(&samples);
        let per_call = samples
            .iter()
            .map(|sample| sample.as_nanos() / ADVANCE_BATCH_CALLS as u128)
            .collect::<Vec<_>>();
        println!(
            "advance_no_due_batch,size={size},calls={ADVANCE_BATCH_CALLS},median_batch_ns={batch_median},median_amortized_call_ns={},raw_batch_ns=[{}],raw_amortized_call_ns=[{}]",
            batch_median / ADVANCE_BATCH_CALLS as u128,
            samples
                .iter()
                .map(|sample| sample.as_nanos().to_string())
                .collect::<Vec<_>>()
                .join(","),
            per_call
                .iter()
                .map(u128::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
    }
}

fn run_queued_restore() {
    for size in [100, 1_000, 5_000] {
        let mut engine = Engine::from_bootstrap(bootstrap(2, false)).unwrap();
        for index in 0..size {
            let proposal = ProposedInteraction::new(
                RequestId::new(format!("pending-{index:08}")),
                ActorId::new("actor-00000000"),
                Vec::new(),
                Vec::new(),
                Some("unsupported".into()),
                None,
                SimMinute::new(1),
            );
            assert!(matches!(
                engine.submit(proposal).unwrap(),
                SubmitOutcome::Pending { .. }
            ));
        }
        let snapshot = encode_snapshot(&engine).unwrap();
        let snapshot_digest = snapshot_digest(&snapshot);
        let mut samples = Vec::new();
        for _ in 0..REPS {
            let started = Instant::now();
            let restored = decode_snapshot(&snapshot).unwrap();
            samples.push(started.elapsed());
            assert_eq!(restored.input_trace().len(), size);
        }
        println!(
            "queued_restore_correctness,size={size},tasks={size},snapshot_bytes={},snapshot_sha256={snapshot_digest}",
            snapshot.len(),
        );
        report("decode_snapshot_queued_validation", size, &samples);
    }
}

fn run_event_history_restore() {
    for size in [100, 500, 1_000] {
        let mut engine = Engine::from_bootstrap(bootstrap(size, false)).unwrap();
        for index in 0..size {
            let proposal = ProposedInteraction::begin_travel(
                RequestId::new(format!("travel-{index:08}")),
                ActorId::new(format!("actor-{index:08}")),
                RouteId::new("route-ab"),
                SimMinute::new(1),
            );
            assert!(matches!(
                engine.submit(proposal).unwrap(),
                SubmitOutcome::Pending { .. }
            ));
        }
        engine.advance_to(SimMinute::new(1)).unwrap();
        engine.advance_to(SimMinute::new(11)).unwrap();
        let event_count = engine.events().len();
        assert_eq!(event_count, size * 2);
        let snapshot = encode_snapshot(&engine).unwrap();
        let snapshot_digest = snapshot_digest(&snapshot);
        let checksum = engine.events().iter().fold(0_u64, |value, event| {
            value.wrapping_mul(131).wrapping_add(event.id.value())
        });

        let mut samples = Vec::new();
        for _ in 0..REPS {
            let started = Instant::now();
            let restored = decode_snapshot(&snapshot).unwrap();
            samples.push(started.elapsed());
            assert_eq!(restored.events().len(), event_count);
            assert_eq!(restored.world().actors().len(), size);
        }
        println!(
            "restore_correctness,size={size},events={event_count},snapshot_bytes={},checksum={checksum},snapshot_sha256={snapshot_digest}",
            snapshot.len(),
        );
        report("decode_snapshot_restore", size, &samples);
    }
}

fn main() {
    if std::env::args().any(|argument| argument == "--advance-batch-only") {
        println!("profile=release,repetitions={REPS},advance_batch_calls={ADVANCE_BATCH_CALLS}");
        run_advance_batch_only();
        return;
    }
    println!("profile=release,repetitions={REPS}");
    run_handoff();
    run_advance_with_future_queue();
    run_queued_restore();
    run_event_history_restore();
}
