# M1 world core — implementation review

**Статус:** implementation review for the authorized M1 slice, 2026-11-11. This review records covered behavior and remaining scope; it does not mark M2/M3 criteria complete. D-001–D-032 remain unchanged.

## Acceptance mapping

| Contract criteria | M1 result | Evidence / boundary |
|---|---|---|
| C1, blocked crossing and timed movement | Covered for the M1 supported case | `blocked_bridge_does_not_mutate_actor_position_or_emit_fact_event` and `travel_occupies_exactly_one_transit_position_until_inclusive_arrival` in `tests/contracts.rs`; M1 evaluates route requirement and travel timing, but does not repair the bridge. |
| C2, competing purchase requests | Partial | `distinct_same_time_requests_contending_for_one_lot_commit_only_the_first_transfer` verifies one commit and conserved quantity for two different same-time request IDs contending for one lot. M1 supports only the modeled, authorized possession transfer; it does not implement trade, consent negotiation, or a purchase law, which remain M2. |
| C3–C5, repair, private information propagation, negotiation | Deferred | Long-running work, NPC knowledge/reasoning, and trade semantics are outside M1. |
| C6, reproducibility | Covered for implemented M1 operations | Ordered `Submit`/`AdvanceTo` trace, deterministic scheduler and RNG state, canonical facts, snapshot round trip, and `two_snapshot_load_continue_cycles_match_uninterrupted_run_and_replay`. |
| C7, save/load during work and beliefs | Partial | M1 preserves transit, fixture-initial private beliefs, ordered queue, RNG, request ledger, trace and diagnostics. It rejects active-work state; generated beliefs and work checkpoints are not implemented. |
| C8, unsupported construction proposal | Covered for unsupported effects | `unsupported_effect_is_honestly_reported_without_factual_mutation` and `empty_effect_proposal_is_unsupported_without_fact_changes`; “unsupported” remains distinct from “impossible.” |
| C9, repair consequences | Deferred | M1 does not implement repair work or change bridge condition. |
| C10, open-ended causal simulation | Deferred beyond M1's bounded supported laws | M1 uses a typed extensible proposal envelope while only implementing travel and supported stock transfer effects. |
| E1, request identity/retry | Covered | `request_id_retries_are_idempotent_and_conflicting_reuse_is_rejected`; exact trace replay records request-ID conflicts as diagnostics and continues. |
| E2, invalid state and arithmetic boundaries | Partial | Fixture/model/request validation, unsupported holder/owner cases, invalid IDs, negative quantities and overflow are tested. The full M2 action matrix is not present. |
| E3, due-task sequence | Covered | Runtime order is inclusive and by `(due_minute, insertion_sequence)`; `equal_due_input_uses_global_insertion_sequence_before_travel_arrival` covers equal-time causal ordering. |
| E4, damaged/incompatible snapshot | Covered | Snapshot checks schema, ruleset, strict fields, cursors, canonical event prefix and SHA-256; adversarial persistence tests cover malformed and structurally invalid restore. |
| E5, save/load transit and pending work | Partial | Transit, scheduled inputs, request ledger and interleaved input trace round-trip; active works remain unsupported in M1. |
| E6–E9 | Deferred | Ownership change/trade, extended action semantics, repair competition and stale work generations require M2 work/action systems. |
| E12, repeated save/load continuation | Covered for the M1 fixture and operations | `two_snapshot_load_continue_cycles_match_uninterrupted_run_and_replay` compares repeated snapshot/load continuation and exact replay. |
| R1–R7, S1–S12 autonomous progression and multi-branch story | Deferred | No autonomous NPC decision loop or repair storyline is implemented in M1. Scenario results are demonstrations of bounded core rules, not a required narrative outcome. |

F1–F8 remain M0 static-fixture/design checks; they do not become runtime behavior merely because the fixture is loaded by the engine. See [M0 review](M0_REVIEW.md) and [M0 acceptance matrix](M0_ACCEPTANCE_MATRIX.md).

## Implemented surface

- Typed identities and simulation minutes; a world model with actor position, multi-route travel, structures, finite stock lots, separate physical holder and legal owner.
- A deterministic inclusive scheduler and owned `splitmix64_v1` state.
- A law-extensible proposal envelope; M1 currently supports movement and a narrowly validated stock possession transfer. Unsupported proposals and pre-attempt rejection do not commit factual changes. Holder, owner, actor identity and consent remain trusted harness inputs; M1 does not authenticate users or represent social consent negotiation.
- Separate ordered factual events and diagnostic outcomes. Input JSONL records `submit` and `advance_to` operations so trace replay preserves their interleaving. Snapshot restore validates the input cursor and state invariants.
- Strict versioned JSON snapshot and canonical `canonical-jsonl-v1` event prefix hashing with SHA-256. The digest detects accidental/corrupt prefix mismatch; it is not a signature or authenticity guarantee for arbitrary snapshots.
- One Cargo example runner for the Old Crossing fixture. It reads all input records before mutating the local engine, supports snapshot save/restore and emits an objective world view and factual event JSONL.

## Verified example behavior

The following commands were run during implementation review:

```sh
cargo run -p lwe-sim --example old_crossing
cargo run -p lwe-sim --example old_crossing -- \
  --inputs scenarios/old_crossing/m1_demo.inputs.jsonl \
  --until 120 --snapshot-out /tmp/lwe-m1-snapshot-120.json \
  --events-out /tmp/lwe-m1-events.jsonl
cargo run -p lwe-sim --example old_crossing -- \
  --snapshot-in /tmp/lwe-m1-snapshot-120.json \
  --snapshot-out /tmp/lwe-m1-snapshot-resumed.json
```

The default example displayed the fixture at T=120. The demonstration trace placed N2 at F after travel, transferred one wood lot's possession to N2 while legal ownership remained with N1, preserved total wood at 12, and left the bridge at condition 40. Its factual event log contained the transfer, travel start, and travel arrival. Restoring the saved snapshot without a later `--until` kept the saved time. This is a bounded fixture result, not autonomous NPC behavior.

## Known M1 limits

- No NPC autonomy, goal formation, private-belief updates, social consent protocol, trade, construction, repair, long-running work, interruption, or stale-work cancellation.
- No user authentication or authority model; caller identity and consent are supplied by a trusted harness. The engine validates modeled facts and supported effect rules, not real-world credentials.
- Only fixture-seeded initial belief records are carried as passive data. M1 does not interpret them or claim epistemic isolation for NPC decisions.
- Snapshot compatibility is explicitly versioned and strict. Unsupported future payloads are rejected; M1 does not silently drop them.
- M2 acceptance items remain deferred. See [acceptance mapping](M0_ACCEPTANCE_MATRIX.md#разделение-сквозных-критериев-между-m1-и-m2) and [project log](PROJECT_LOG.md).

## Verification record

Final fresh workspace verification passed:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Results: formatting passed; Clippy passed with warnings denied; **63 tests passed, 0 failed** (library unit tests 8, adversarial 16, contracts 14, example argument parsing 7, persistence 6, runtime 12; helper-only `old_crossing` target and doctests each contain 0 tests). CLI smoke checks passed for the default T=120 fixture, the demo input trace and its three factual events, snapshot restore/resume, recorded request-ID conflict replay, and malformed `--until` input returning an explicit error.

In this shell, Rust binaries are not initially on `PATH`. To use the pinned installed toolchain, first run:

```sh
export PATH="$(dirname "$(rustup which --toolchain 1.96.1 rustc)"):$PATH"
```

The documented Cargo commands then use the pinned `1.96.1` toolchain from the repository's `rust-toolchain.toml`.
