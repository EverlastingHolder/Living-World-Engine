# M1 World Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement the M1 objective world core for deterministic movement, causal state changes, resource accounting, event history, snapshots, replay, and a runnable CLI example, without NPC AI.

**Architecture:** A Rust 2024 workspace contains an authoritative `lwe-sim` library and a thin example executable that loads fixtures/traces and displays results. A scenario-neutral `WorldBootstrap` carries generic world/configuration and immutable provenance; Old Crossing v0 adapts into it, while scenario metadata is optional and opaque. Current agent-private payloads are separately snapshotted as opaque per-actor data, with no M1 knowledge behavior. Domain changes enter through typed proposals and validated engine transitions; runtime time, scheduler order, RNG, event history, and full snapshot state are serialized so identical inputs replay identically.

**Tech Stack:** Stable Rust 1.96.1; `serde` with derive, `serde_json`, and `sha2`; no ECS, async runtime, database, network service, or LLM integration.

**Spec:** `docs/M0_IMPLEMENTATION_CONTRACT.md`, `docs/M0_ACCEPTANCE_MATRIX.md`, `docs/ENGINEERING_WORKFLOW.md`, `docs/RUST_GUIDELINES.md`, `docs/REPOSITORY_STRUCTURE.md`, and `scenarios/old_crossing/fixture.v0.json`.

## Global Constraints

- Preserve accepted D-001–D-032; the M0 fixture and implementation contract do not create D-033.
- `advance_to(target)` is inclusive: execute scheduled work with due time `<= target`; reject backward time without mutating state.
- Use typed IDs/units, checked arithmetic, one authoritative state owner, validated atomic commits, ordered scheduling, and an owned versioned RNG.
- Distinguish physical holder, legal owner, consent, and cause; do not create or remove resources without an accounted cause.
- Proposals remain open-ended and law-extensible; unsupported means unsupported by this model, not impossible. The engine alone commits objective facts.
- Preserve unsupported/unknown JSON payloads as data or reject them explicitly; never silently drop state. Reject unsupported snapshot versions/fields and non-finite numeric values.
- Snapshot/event integrity uses `sha256-jsonl-v1`: compact canonical UTF-8 JSON object per factual-event line, one LF after each record including the last; recursively sorted object keys, array order preserved, no BOM/CRLF/extra whitespace; SHA-256 over exact prefix bytes, lower-case hex. Event order remains causal/commit order.
- M1 implements no NPC decision-making, repair stages, trade negotiation, observation/messaging, or other M2/M3 behavior.
- Keep library APIs independent of filesystem/CLI. CLI depends on `lwe-sim`; the library does not depend on CLI.

## Review Focus

- Duplicate IDs, dangling references, or invalid `InTransit` endpoints in fixture/snapshot input must return an error before exposing a world; pin with `fixture_rejects_duplicate_identity_inside_the_same_component_kind` and fixture/restore reference-validation tests.
- Negative/overflowing stocks, time, or scheduler sequence must fail atomically and leave canonical state unchanged; pin with `sequence_overflow_fails_without_inserting_or_advancing_state` and domain boundary tests.
- Equal-time tasks and the exact `advance_to(target)` boundary must follow `(due_minute, insertion_sequence)` and leave later work pending; pin with `due_tasks_are_popped_inclusively_and_in_due_sequence_order` and engine time-boundary tests.
- Corrupt/truncated event JSONL, wrong cursor/hash, unknown snapshot schema/fields, or partial state must be rejected without a partially restored engine; pin with `snapshot_restore_rejects_wrong_event_hash_cursor_schema_and_unknown_fields` and `snapshot_restore_rejects_truncated_event_prefix_even_when_digest_matches` in `tests/persistence.rs`.
- Snapshot state with an unsupported holder/owner reference must fail the current M1 domain/capability validator even if its event-prefix digest is recomputed; SHA-256 is an event-prefix integrity check, not a snapshot signature.
- Immutable bootstrap private payload and current opaque per-actor state must round-trip independently; current actor keys must resolve to the current world. Pin with `current_agent_private_state_is_distinct_from_immutable_initial_payload` and `snapshot_restore_rejects_private_payload_for_unknown_actor`.
- Causal events need reserved IDs and explicit parent links; event-array order remains causal rather than sorted by numeric ID. Pin with `arrival_causality_and_reserved_event_ids_survive_interleaved_snapshot_resume`.
- Event IDs are unique within one worldline, not globally across snapshot forks. Failed `AdvanceTo` rolls back all prior due commits and its trace entry; a fatal due-now `Submit` may remain recorded as pending without changing facts/events or claiming success.
- Unsupported proposal payloads and absent laws must remain unsupported rather than being silently discarded or labeled impossible; pin with `unsupported_effect_is_honestly_reported_without_factual_mutation` in `tests/contracts.rs` and `empty_effect_proposal_is_unsupported_without_fact_changes` in `tests/adversarial.rs`.

---

### Task 1: Workspace bootstrap

**Files:**
- Create: `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.gitignore`
- Create: `crates/lwe-sim/Cargo.toml`, `crates/lwe-sim/src/lib.rs`

**Interfaces:** Workspace contains the `lwe-sim` library crate; `lib.rs` exports only implemented modules.

- [x] Create the Rust 2024 workspace with a minimal simulation library and workspace dependencies.
- [x] Build once, pin the tested compiler to 1.96.1, then run checks with that toolchain.
- [x] Run `cargo check --workspace`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.

**Status:** Workspace skeleton prepared and verified before domain modules were exported; at that point the test suite contained zero behavioral tests. Re-run full checks after all M1 modules are complete.

### Task 2: Typed world model and fixture loader

**Files:**
- Modify: `crates/lwe-sim/src/model.rs`
- Modify: `crates/lwe-sim/src/fixture.rs`
- Test: `crates/lwe-sim/tests/contracts.rs`, `crates/lwe-sim/tests/old_crossing.rs`

**Interfaces:** `Fixture::from_json_str`/fixture parse and Old Crossing v0 loader produce a validated fixture; `Fixture::into_bootstrap` adapts it to generic inputs. `WorldState::from_parts` is a public validated initializer and `Engine::from_bootstrap` accepts worlds without scenario metadata. Position is an exclusive `AtLocation` or `InTransit` state. IDs are stable newtypes.

- [x] Test valid fixture IDs, locations/routes, structure conditions, finite stock lots, holder/owner distinction, and transit route references.
- [x] Test duplicate/global-collision IDs, dangling references, invalid transit state, and negative/overflowing quantities; reject fixture/world construction without exposing partial state.
- [x] Implement only the typed model and fixture validation needed by the tests; do not add NPC planner, repair, or trade behavior.
- [x] Run targeted fixture/domain tests and final workspace checks.

### Task 3: Deterministic clock, scheduler, and RNG

**Files:**
- Modify: `crates/lwe-sim/src/runtime.rs`
- Test: `crates/lwe-sim/tests/runtime.rs`

**Interfaces:** `SimMinute`, `Sequence`, `Scheduler`, serializable scheduler state, and `SplitMix64` provide inclusive due-task processing and reproducible RNG state.

- [x] Test due-time boundary, same-minute insertion order, past scheduling rejection, sequence overflow, stable restore ordering, and RNG golden vectors/state serialization.
- [x] Implement checked scheduler/RNG state transitions and explicit restore validation.
- [x] Run `cargo test -p lwe-sim --test runtime` and `cargo clippy -p lwe-sim --lib -- -D warnings`.

**Status:** 12 runtime tests passed; runtime-owned rustfmt check and library Clippy passed. These targeted checks do not verify the full M1 workspace.

### Task 4: Authoritative engine transitions

**Files:**
- Create/modify: `crates/lwe-sim/src/engine.rs`
- Modify: `crates/lwe-sim/src/model.rs`, `crates/lwe-sim/src/events.rs` (only if required by the accepted event model)
- Test: `crates/lwe-sim/tests/contracts.rs`, `crates/lwe-sim/tests/old_crossing.rs`

**Interfaces:** `Engine::new(Fixture)`, `Engine::submit(ProposedInteraction)`, `Engine::advance_to(SimMinute)`, and read-only world/event/time views. `advance_to` is inclusive. One operation validates all preconditions, resource/holder/owner/consent/cause rules, then commits atomically or returns a typed non-success result.

- [x] Test direct-route rejection at bridge condition 40, legal movement duration and unique physical position, and state invariants after each transition.
- [x] Test same-time inputs in insertion order, duplicate request IDs, resource conservation, checked overflow/backward-time refusal, and deterministic event order.
- [x] Test unsupported extensible proposals remain distinguishable from impossibility and cannot mutate facts without an applicable law.
- [x] Implement only M1 transitions; leave trade negotiation, repair work, observation/message semantics, and NPC AI to later milestones.
- [x] Run targeted engine tests and final workspace checks.

### Task 5: Lossless snapshot, input trace, and event JSONL

**Files:**
- Create: `crates/lwe-sim/src/persistence.rs`
- Modify: `crates/lwe-sim/src/lib.rs`, `crates/lwe-sim/src/engine.rs` (crate-private state snapshot/restore boundary only), `crates/lwe-sim/src/events.rs`
- Test: `crates/lwe-sim/tests/persistence.rs`
- Unit test: `crates/lwe-sim/src/events.rs`

**Interfaces:**
- `encode_snapshot(&Engine) -> Result<String, SnapshotError>`
- `decode_snapshot(&str) -> Result<Engine, SnapshotError>`
- `decode_inputs_jsonl(&str) -> Result<Vec<InputTraceRecord>, InputTraceError>` with line-aware errors and preserved operation order; records are tagged `Submit(ProposedInteraction)` or `AdvanceTo(SimMinute)`
- `encode_inputs_jsonl(&Engine) -> Result<String, InputTraceError>` for the exact ordered API operation trace
- `encode_events_jsonl(&Engine) -> Result<String, SnapshotError>` for factual events only
- `encode_diagnostics_jsonl(&Engine) -> Result<String, SnapshotError>` for recorded outcomes/diagnostics, without private knowledge
- `Engine::snapshot_state`/`restore` remain crate-private and validate the complete state before returning it.
- Snapshot schema/rules are `lwe.snapshot.v2` / `lwe-m1-rules-v2`. The envelope keeps `bootstrap` (initial world/config/initial private payload/optional scenario metadata) distinct from current `world_facts` and current opaque `agent_private_state`; it stores scheduler/RNG/request state, input-trace cursor, ordered diagnostics, monotonic event allocator and factual event prefix/cursor/digest. Current private data validates actor references but is not required to equal immutable initial data. Snapshot v1 is explicitly rejected, without implicit migration. M1 active work state is rejected if nonempty.

- [x] Test exact snapshot round-trip of facts, active law/ruleset versions, time, fixture/private initial data, queue/next sequence, RNG algorithm/state/draw count, request ledger/allocators, factual event prefix/cursor, diagnostic records, and input trace/cursor.
- [x] Test and implement canonical event JSONL bytes, causal record/array order, SHA-256 known vectors including the empty prefix, and non-finite rejection in `events.rs`.
- [x] Test wrong digest/cursor, malformed event prefix, unknown versions/fields, and line-aware input errors in persistence tests.
- [x] Test structurally unsupported stock holder data even with a recomputed event digest.
- [x] Test scenario-neutral bootstrap with no scenario metadata, current opaque agent-private state differing from initial state, and explicit v1 snapshot rejection.
- [x] Test current private-state actor key validation and arrival event causal parent/reserved-ID round-trip.
- [x] Test Submit/AdvanceTo interleaving replay, including due-now effects; replay from a snapshot applies only records after its saved input cursor, never replaying the prefix.
- [x] Test two full save/restore/continue cycles against identical canonical facts and causal event bytes; no historical events are re-applied.
- [x] Test that rejected/unsupported proposals create diagnostic records but no factual event, and that factual-event and diagnostic JSONL outputs remain separate.
- [x] Implement strict reject-or-preserve behavior: unknown snapshot fields/versions fail explicitly; proposal payload values are retained; run world and M1 stock-holder/owner validation after deserialization; no partially restored engine escapes.
- [x] Run targeted persistence tests: `cargo test -p lwe-sim --test persistence` → 11 passed; core/review targeted suites also pass: engine 17, contracts 14, regressions 9.
- [x] Rerun full workspace fmt/Clippy/test after the architecture-review follow-up; see final 91-test result below.

### Task 6: Runnable Old Crossing example

**Files:**
- Create: `crates/lwe-sim/examples/old_crossing.rs`, `scenarios/old_crossing/m1_demo.inputs.jsonl`
- Modify: root `README.md`

**Interfaces:** The example loads Old Crossing v0, optionally parses a complete ordered JSONL input trace before applying it, advances the engine inclusively, and displays objective facts plus factual events. An input file paired with snapshot S is the trace suffix after S's input cursor; a full exported trace replays from its original starting fixture. File I/O stays in the example; no second crate is added until a real CLI boundary requires it.

- [x] Add a thin runnable example to the existing simulation crate; avoid a second CLI crate unless the implemented example demonstrates a concrete need.
- [x] Demonstrate loading the fixture, movement/route availability, snapshot save/restore, replay, and a short transparent output.
- [x] Verify malformed input causes an explicit error before mutating the running world; do not imply a successful trade/repair or NPC autonomy.
- [x] Run the documented CLI example and all workspace checks.

### Task 7: Final M1 contract and review

**Files:**
- Modify: `docs/M0_IMPLEMENTATION_CONTRACT.md`, `docs/M0_ACCEPTANCE_MATRIX.md`, `docs/PROJECT_LOG.md`, root `README.md` only if the example is documented there

- [x] Update contract facts only where implementation or approved choices require it; keep M1/M2 test splits explicit.
- [x] Check every M1 acceptance item and Review Focus test against actual output; list unimplemented/deferred items honestly in `docs/M1_REVIEW.md`.
- [x] Run fresh full workspace checks after the review follow-up: fmt and Clippy with warnings denied passed; workspace tests passed **91/91**.
- [x] Complete the independent final diff review with no blockers. Do not push or merge.

**Verification history:** before the architecture-review follow-up, `cargo fmt --all -- --check` and workspace Clippy passed; `cargo test --workspace` passed **63 tests, 0 failed**. Fresh follow-up verification passed `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` with **91 tests passed, 0 failed** (22 unit, 16 adversarial, 14 contracts, 7 example argument parsing, 9 M1 review regressions, 11 persistence, 12 runtime; doctests 0). CLI smoke checks verified v2 snapshot/rules, T=120 with N2 at F and three events, restore/resume at T=120, and explicit v1 rejection. M1 review maps partial C2 coverage to the explicit same-minute, distinct-request contention test; full purchase/consent semantics remain M2.
