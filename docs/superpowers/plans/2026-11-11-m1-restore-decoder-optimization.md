# M1 Restore Decoder Optimization Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Reduce M1 v3 snapshot restore time by removing redundant JSON-value conversion, per-event reserialization, and avoidable owned-key copies while preserving strict validation and identical restored state.

**Architecture:** Deserialize the typed v3 snapshot envelope directly on the success path, probing only the version header when typed parsing fails so unsupported-version errors retain precedence. Validate the canonical event prefix with a reusable per-line writer and borrowed lookup keys; keep the event bytes, SHA-256 contract, snapshot schema, and ruleset unchanged.

**Tech Stack:** Stable Rust 2024, pinned Rust 1.96.1, `serde`, `serde_json`, and `sha2`; no added dependencies.

**Spec:** `docs/M1_REFACTOR_REPORT.md`, `docs/M1_REVIEW.md`, `docs/ENGINEERING_WORKFLOW.md` (existing v3 restore and replay contract; this plan is M1-only).

## Global Constraints

- Work only on `feat/m1-world-core`, based on `a2375b4511372f69d80a075a116d24aeaa8e87ed` for the new before/after comparison.
- Preserve D-001–D-032, M1 behavior, event causal order, exact canonical JSONL/hash semantics, strict snapshot checks, and v3 schema/ruleset identifiers.
- Do not add schema migration, M2 behavior, NPC AI, dependencies, databases, async runtimes, or ECS.
- Keep benchmark fixture construction and correctness assertions outside timed regions; preserve raw samples and source/toolchain/machine details with the result.
- Preserve the pre-existing user edits in `AGENTS.md`, `docs/ENGINEERING_WORKFLOW.md`, `docs/ENGINE_ARCHITECTURE.md`, `docs/PROJECT_LOG.md`, and `docs/RUST_GUIDELINES.md`.

## Review Focus

- Duplicate known fields at top level or nested in bootstrap must reject without silently choosing a value — `restore_optimization::duplicate_snapshot_fields_reject` and `restore_optimization::duplicate_nested_config_field_reject`.
- Sparse or legacy snapshots with unsupported versions must continue to report the explicit unsupported-version error before unrelated missing-field errors — existing persistence version-rejection tests.
- Corrupt, reordered, malformed, or hash-mismatched event prefixes must still reject — existing persistence and restore regression suites.
- Valid v3 snapshots with pending work and large event histories must restore to the same state and canonical event hash — snapshot round-trip, replay, and restore optimization integration tests.
- Profiling instrumentation and timing runs must not contaminate timed decode work or be reported as end-to-end measurements unless the timed API includes the full operation.

---

## File Responsibilities

- `crates/lwe-sim/src/persistence.rs`: typed fast-path decode, error/version precedence, borrowed/per-line prefix validation.
- `crates/lwe-sim/src/engine/validation.rs`: avoid cloning owned IDs/payloads for temporary restore indexes while preserving checks.
- `crates/lwe-sim/tests/restore_optimization.rs`: focused correctness regressions, including duplicate-field rejection.
- `crates/lwe-sim/examples/restore_perf.rs`: isolated restore workloads and optional stage profiling; no timing assertions in tests.
- `docs/benchmarks/m1-restore-optimization/`: sanitized synthetic benchmark inputs, raw baseline/after timings, stage profile and environment metadata.
- `docs/M1_RESTORE_OPTIMIZATION_REPORT.md`: measured results, methodology, semantic equivalence evidence, and remaining bounds.
- `docs/M1_REVIEW.md`, `README.md`, and append-only `docs/PROJECT_LOG.md`: concise links/status after measured verification completes.

### Task 1: Pin restore semantics before optimization

**Interfaces:** Uses current v3 `decode_snapshot`, `SnapshotEnvelope`, and canonical event prefix contract. The integration test file has been added; current baseline exhibits three expected duplicate-field failures.

- [x] Re-run the focused duplicate-field cases against the unoptimized source: duplicate `schema_version` (same value), duplicate `schema_version` (conflicting value), and duplicate nested `bootstrap.config.start_minute` failed as expected on baseline.
- [x] Keep the other five restore-optimization assertions green, including valid round trips, version precedence, and malformed prefix/hash rejection.
- [ ] Do not weaken tests to match the current decoder's acceptance of duplicate fields.

### Task 2: Optimize typed snapshot decoding

**Interfaces:** `decode_snapshot(input: &str) -> Result<Engine, SnapshotError>` remains the public entry point and preserves current error types/messages where contractual.

- [x] Add a direct typed-envelope deserialization success path and remove the intermediate `serde_json::Value` conversion for valid v3 snapshots.
- [x] On direct parse failure only, inspect the minimal version header using ignored values so sparse/legacy unsupported versions retain explicit version-error precedence.
- [x] Preserve duplicate-field rejection, unknown top-level field rejection, and opaque optional scenario JSON behavior.
- [x] Run the focused duplicate-field and version-precedence cases; all pass.

### Task 3: Optimize event-prefix validation and restore indexes

**Interfaces:** Keep the serialized `canonical-jsonl-v1` prefix and SHA-256 digest identical. Keep restore validation in the current decoder/engine restore boundary.

- [x] Reuse a writer/buffer while encoding one event per line and compare the canonical bytes as a stream/prefix, avoiding a whole second encoded string and per-event throwaway allocations.
- [x] Build temporary validation maps from borrowed IDs/requests where lifetimes permit, avoiding cloned `RequestId`/proposal payloads without changing duplicate or linkage checks.
- [x] Run the persistence and restore regression suites, including event order, prefix mismatch, malformed event, reserved ID, and request ledger cases.

### Task 4: Measure comparable behavior

**Interfaces:** Follow the existing harness style in `crates/lwe-sim/examples/m1_perf.rs`; use a separate restore-focused harness and preserve v3 snapshot fixtures.

- [x] Capture a fresh before profile from clean revision `a2375b4511372f69d80a075a116d24aeaa8e87ed` and compare after against the same source/workload, toolchain, machine, release flags, and clean target directory.
- [x] Cover pending queue snapshots at 100, 1,000, 5,000, 10,000, and 20,000 tasks; event snapshots at 200, 1,000, 2,000, and 5,000 events. The report limits event-history conclusions to the largest measured case, 5,000 events.
- [x] Record snapshot bytes, seven raw samples, median and range, semantic digest/checksum, and measured stages. Separate setup/profiling overhead from the timed public decode API; avoid claiming a universal JSON or total-restore bottleneck from partial measurements.
- [x] Store only synthetic inputs and redacted environment details; do not check in hostnames, serials, UUIDs, or private local artifacts.

### Task 5: Document and verify the result

**Interfaces:** Report actual source revisions, commands and results, keeping earlier local-transaction results clearly identified as historical context rather than the fresh baseline for this optimization.

- [x] Add `docs/M1_RESTORE_OPTIMIZATION_REPORT.md` with before/after numbers, raw artifact links, exact methodology, v3 invariants, correctness results, and measured remaining bounds.
- [x] Append one dated section at the end of `docs/PROJECT_LOG.md` without altering the existing user-added opening entry. The scoped optimization report contains the evidence; existing README and M1 review remain unchanged.
- [x] Run formatting, focused tests, full workspace tests, Clippy with warnings denied, CLI save/restore/replay smoke checks, `git diff --check`, and document-link/status review on the final source state.
- [x] Report actual outcomes and limits. Do not infer a final test count from the old 97-test report or add a schema/ruleset version bump without an actual serialized-contract change.

## Acceptance

- Valid v3 snapshots deserialize directly and restore to the same objective world, queue, events, request ledger, RNG and trace.
- Duplicate known fields reject. Unsupported versions retain explicit precedence; malformed snapshots and event prefixes still fail.
- Canonical event-prefix bytes and digest remain identical for valid snapshots; schema remains `lwe.snapshot.v3` and rules remain `lwe-m1-rules-v3`.
- Before/after benchmarks share a clean baseline, workload, environment, toolchain and release profile. Raw samples and stage data are checked in with synthetic-only metadata.
- The report states measured timing and allocations only where actually measured, describes remaining validation costs, and does not present earlier M1 refactor timings as a fresh baseline.
- Only M1 restore internals, associated tests/benchmark artifact and scoped documentation are changed; no M2 or NPC AI work starts.
