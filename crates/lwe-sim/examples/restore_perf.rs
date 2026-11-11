//! Reproducible snapshot restore workloads used to compare M1 restore changes.
//! Fixture construction, encoding, semantic checks, and reporting are outside timers.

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

const WARMUPS: usize = 2;
const REPS: usize = 7;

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

fn snapshot_digest(snapshot: &str) -> String {
    format!("{:x}", Sha256::digest(snapshot.as_bytes()))
}

fn median(samples: &[Duration]) -> u128 {
    let mut nanos = samples.iter().map(Duration::as_nanos).collect::<Vec<_>>();
    nanos.sort_unstable();
    nanos[nanos.len() / 2]
}

fn report(kind: &str, size: usize, snapshot: &str, samples: &[Duration]) {
    let raw = samples
        .iter()
        .map(|sample| sample.as_nanos().to_string())
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "restore_perf,kind={kind},size={size},snapshot_bytes={},snapshot_sha256={},warmups={WARMUPS},repetitions={REPS},median_ns={},raw_ns=[{raw}]",
        snapshot.len(),
        snapshot_digest(snapshot),
        median(samples),
    );
}

fn queued_snapshot(size: usize) -> String {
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
    let restored = decode_snapshot(&snapshot).unwrap();
    assert_eq!(restored.input_trace().len(), size);
    assert_eq!(encode_snapshot(&restored).unwrap(), snapshot);
    snapshot
}

fn event_snapshot(size: usize) -> String {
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
    assert_eq!(engine.events().len(), size * 2);
    let snapshot = encode_snapshot(&engine).unwrap();
    let restored = decode_snapshot(&snapshot).unwrap();
    assert_eq!(restored.events().len(), size * 2);
    assert_eq!(restored.world().actors().len(), size);
    assert_eq!(encode_snapshot(&restored).unwrap(), snapshot);
    snapshot
}

fn measure(kind: &str, size: usize, snapshot: &str, expected_count: usize) {
    for _ in 0..WARMUPS {
        let restored = decode_snapshot(snapshot).unwrap();
        assert_eq!(
            if kind == "queue" {
                restored.input_trace().len()
            } else {
                restored.events().len()
            },
            expected_count
        );
    }
    let mut samples = Vec::with_capacity(REPS);
    for _ in 0..REPS {
        let started = Instant::now();
        let restored = decode_snapshot(snapshot).unwrap();
        samples.push(started.elapsed());
        assert_eq!(
            if kind == "queue" {
                restored.input_trace().len()
            } else {
                restored.events().len()
            },
            expected_count
        );
    }
    report(kind, size, snapshot, &samples);
}

fn main() {
    println!("profile=release,warmups={WARMUPS},repetitions={REPS}");
    for size in [100, 1_000, 5_000, 10_000, 20_000] {
        let snapshot = queued_snapshot(size);
        measure("queue", size, &snapshot, size);
    }
    for (size, events) in [(100, 200), (500, 1_000), (1_000, 2_000), (2_500, 5_000)] {
        let snapshot = event_snapshot(size);
        measure("events", events, &snapshot, events);
    }
}
