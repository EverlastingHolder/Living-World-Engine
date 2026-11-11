# M1 Local Transactions Refactor Report

**Status:** implementation, focused checks, and final workspace verification complete.

## Scope and result

The M1 engine was split into a small public coordinator and private modules for changes, rules, state, transactions, event/request types, and restore validation. Routine operations now journal touched state instead of cloning the full engine/world/scheduler. The ordered scheduler uses a `BTreeMap` keyed by `(due_minute, insertion_sequence)`. Runtime event lookups use a derived, nonserialized event index.

Travel arrival tasks now store an explicit `start_event_id`. Causality follows that ID rather than deriving a parent from adjacent numeric IDs. This serialized task payload change advances the snapshot schema and ruleset to `lwe.snapshot.v3` / `lwe-m1-rules-v3`; v1 and v2 are explicitly rejected without migration. The event envelope and canonical JSONL/hash format remain unchanged.

M1 boundaries and accepted D-001–D-032 are unchanged. No NPC AI, M2 work system, database, HTTP API, async runtime, ECS, event-sourcing infrastructure, or new crate was added.

## Structure and transaction boundaries

| File | Responsibility |
|---|---|
| `crates/lwe-sim/src/engine.rs` | Public coordinator, request submission, time advancement, restore entry point |
| `crates/lwe-sim/src/engine/changes.rs` | Typed prepared and validated M1 changes and their application |
| `crates/lwe-sim/src/engine/rules.rs` | Travel and possession-transfer rule checks |
| `crates/lwe-sim/src/engine/state.rs` | Owned restore state and borrowed snapshot view |
| `crates/lwe-sim/src/engine/transaction.rs` | Undo journal for changed entities, scheduler operations, allocators, ledger entries, and appended history |
| `crates/lwe-sim/src/engine/types.rs` | Event, request, input, and scheduled-task types |
| `crates/lwe-sim/src/engine/validation.rs` | Snapshot validation and restore-time derived indexes |
| `crates/lwe-sim/src/runtime.rs` | Ordered scheduler and rollbackable queue operations |
| `crates/lwe-sim/src/persistence.rs` | Borrowed production snapshot encoding and strict owned decoding |

`advance_to` processes tasks against the live state while recording undo operations. On an error it reverses those operations, so earlier due tasks in the same call do not remain committed. A single operation records the prior values of the touched actor or stock lot, scheduler changes, allocator values, request status, and history lengths; it does not copy the full world or event history.

Applying a prepared change remains fallible for unexpected internal map/scheduler invariant failures. Normal domain rejection remains a typed outcome, while an internal failure propagates as an engine error and the outer journal reverses the current advance.


Event IDs are opaque identities, not causal timestamps. Restore still checks ID uniqueness, that reserved and emitted IDs do not collide, and that the next allocator value is above them. The causal relationship is the explicit event parent link and no complete allocation-history audit is claimed.

## Remaining full clones

- `Engine::from_bootstrap` clones the bootstrap's initial `WorldState` into the mutable current world. The bootstrap remains immutable snapshot provenance while current facts evolve independently.
- `Engine::from_bootstrap` clones the initial opaque per-agent payload into current per-agent state. Initial data and current state are separate values with separate persistence semantics.
- `Engine::snapshot_state` clones full state only under `#[cfg(test)]` for owned rollback/restore assertions. Production snapshot serialization uses the borrowed `EngineStateRef` / `SnapshotEnvelopeRef` and borrowed scheduler task sequence.

Production snapshot encoding still allocates the JSON output and canonical event-prefix bytes/string required by the serialized format. That work is proportional to the serialized payload size; it is not a clone of the engine state. Small ID/value copies and cloning an individual request/effect payload for typed deserialization remain local operations.

## Source size

Before the split, `engine.rs` was 2,159 lines, with 1,614 production lines before its in-file test module and 545 test lines. After the split, `engine.rs` is 288 lines; the production modules total 1,991 lines (`changes`, `rules`, `state`, `transaction`, `types`, and `validation`), and `engine/tests.rs` is 587 lines. The coordinator is 1,326 lines smaller. The separated production code is 377 lines larger in total than the previous production portion, reflecting explicit transaction/index structures and module boundaries; this refactor is not a total LOC reduction.

## Performance measurements

Both runs used the same benchmark source/workload and machine: Apple M1, 16 GiB RAM, macOS 27.2 arm64, Rust 1.96.1, release profile, seven samples per case. Baseline source is a clean git archive of `cab791cd60c56a71c0266a9e633241bbfb8d8b8e`; the after run used this refactor. Fixture construction and correctness assertions were outside timed regions. Snapshot digests normalize only `schema_version` and `engine_ruleset_version`; **all 12 of 12 normalized snapshot digests matched**.

| Operation | Size | Before median | After median | Observation |
|---|---:|---:|---:|---|
| Submit one handoff | 100 actors | 0.280 ms | 0.025 ms | 11.2× faster |
| Submit one handoff | 1,000 actors | 2.828 ms | 0.020 ms | 143.5× faster |
| Submit one handoff | 5,000 actors | 8.646 ms | 0.024 ms | 353.5× faster |
| Batch: 1,000 no-due advances | 100 future tasks | 34.027 ms (33.836–64.240) | 20.167 µs (19.792–55.750) | Workload-specific; after batches are small and noise-sensitive. |
| Batch: 1,000 no-due advances | 1,000 future tasks | 294.740 ms (291.913–297.352) | 19.709 µs (19.334–43.833) | Workload-specific; after batches are small and noise-sensitive. |
| Batch: 1,000 no-due advances | 5,000 future tasks | 1,516.863 ms (1,502.962–1,543.857) | 11.375 µs (9.708–15.459) | Workload-specific; after batches are small and noise-sensitive. |
| Restore queued tasks | 100 tasks | 0.377 ms | 0.393 ms | 4.1% slower; effectively similar at this size. |
| Restore queued tasks | 1,000 tasks | 3.996 ms | 3.914 ms | 2.1% faster. |
| Restore queued tasks | 5,000 tasks | 23.487 ms | 20.071 ms | 14.5% faster. |
| Restore event history | 200 events | 1.511 ms | 1.537 ms | 1.7% slower; effectively similar at this size. |
| Restore event history | 1,000 events | 8.881 ms | 7.857 ms | 11.5% faster. |
| Restore event history | 2,000 events | 21.418 ms | 16.343 ms | 23.7% faster. |

The single-call no-due advancement medians (41/42/167 ns after) are below reliable timer resolution. The 1,000-call batches produce measurable aggregate totals, but their after-runs remain sensitive to cache warmth, input-trace buffer growth, and run-level noise. Treat them as workload-specific observations, not a universal speedup. Batch snapshot digests match 3/3 in addition to the 12/12 primary workload digests. Restore remains partly dominated by JSON decoding and snapshot/event-prefix validation; at the smallest cases, timing variation is larger than the measured difference.

Raw seven-sample outputs are retained in [before](benchmarks/m1-local-transactions/before.txt), [after](benchmarks/m1-local-transactions/after.txt), [batch before](benchmarks/m1-local-transactions/batch-before.txt), and [batch after](benchmarks/m1-local-transactions/batch-after.txt). The benchmark source is [`examples/m1_perf.rs`](../crates/lwe-sim/examples/m1_perf.rs). Reproduce after-run cases with `cargo run --release --offline -p lwe-sim --example m1_perf` and `cargo run --release --offline -p lwe-sim --example m1_perf -- --advance-batch-only`. Baseline results used an archive of commit `cab791cd60c56a71c0266a9e633241bbfb8d8b8e` with the same benchmark source, under `/tmp/lwe-m1-baseline`; the archived build command and method notes are in `/tmp/lwe-m1-baseline/README.txt`.

## Verification

Focused checks run on pinned Rust 1.96.1:

- `cargo test -p lwe-sim --test persistence` — 13 passed, 0 failed.
- `cargo test -p lwe-sim --test m1_review_regressions` — 10 passed, 0 failed.
- `cargo fmt --all -- --check` — passed.
- `cargo clippy --workspace --all-targets -- -D warnings` — passed.
- `cargo test --workspace` — **97 passed, 0 failed** (25 library unit, 16 adversarial, 14 contracts, 7 example argument parsing, 10 review regressions, 13 persistence, 12 runtime; 0 helper tests and 0 doctests).
- CLI demo at T=120 — confirmed N2 at F, wood total 12, generated lot legal owner N1, three factual events, and the travel-arrival parent link. Snapshot reload without `--until` preserved saved state/time; a v2 header was explicitly rejected.
- `git diff --check` — passed.

These checks cover v3 snapshot shape/round-trip, explicit v1/v2 rejection, a pending arrival whose reserved ID has a gap from its start event ID, malformed restore cases, and round-tripping a 200-event history. The workspace suite, Clippy, formatting, CLI checks, and diff check passed on the final source state.
