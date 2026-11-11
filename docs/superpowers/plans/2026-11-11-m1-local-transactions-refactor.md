# M1 Local Transactions Refactor Plan

> **For agentic workers:** Follow this plan task by task and keep each step independently reviewable.

**Goal:** Reduce mutation cost and engine complexity in the existing M1 world core while preserving its observable behavior and atomicity.

**Scope:** Refactor only M1 internals on `feat/m1-world-core`. Keep M2, NPC AI, ECS, async, databases, event sourcing infrastructure, and extra dependencies out of scope. Breaking internal API and old snapshot compatibility are allowed when required. The arrival task now carries an explicit causal start-event ID, so snapshots/rules advance to v3; v1 and v2 are rejected without migration.

**Invariants:** Preserve typed errors and outcomes, deterministic scheduling and event order, causal parent links and reserved event IDs, request idempotency/conflict handling, all-or-nothing due-task advancement, interruption-ready stale-work boundaries, finite resource accounting, and the distinction between unsupported and impossible proposals. No direct mutation outside validated engine transitions.

## Tasks

### Task 1: Capture comparable baseline evidence

- [x] Use pinned Rust 1.96.1 and record baseline correctness results.
- [x] Record the benchmark workload, host details, raw results, and measurement limits in the local benchmark artifacts. Do not use timing assertions in tests.

### Task 2: Split engine responsibilities

- [x] Keep `Engine` as the public coordinator/facade and move cohesive domain work behind private modules or focused helpers without changing public behavior.
- [x] Add or adapt behavior-focused tests before code changes; preserve typed validation and error mapping.

### Task 3: Use local transactional changes

- [x] Replace routine whole-`Engine`, `WorldState`, and scheduler clones with validated changes that stage only touched components/entities and their allocators/events.
- [x] Preserve all-or-nothing `advance_to` across multiple due tasks with a reversible journal or equivalent bounded transaction boundary. Keep any necessary full clone explicit and justified.

### Task 4: Bound hot-path scheduling and event checks

- [x] Use ordered scheduler operations and reversible updates without queue-wide shifts/scans per small mutation.
- [x] Maintain nonserialized derived event indexes for runtime validation and rebuild/validate them in one pass during restore. Preserve causal insertion order and event ID semantics.
- [x] Keep restore scans linear/indexed: do not rescan the entire event history per event/request or clone the queue to validate it.

### Task 5: Serialize snapshots from borrowed state

- [x] Serialize production snapshots directly from a borrowed engine-state view, including the world, ledger, traces, diagnostics, events, and scheduled tasks.
- [x] Keep the owned checkpoint test-only. Advance to snapshot/rules v3 for the new explicit `start_event_id` task field; retain the v2 envelope shape apart from that required payload field.
- [x] Add regressions for v1/v2 rejection, explicit causal linkage with a reserved-ID gap, snapshot round-trip, and strict decode validation.

### Task 6: Update documentation and verify

- [x] Update `README.md`, `docs/REPOSITORY_STRUCTURE.md`, `docs/M1_REVIEW.md`, this plan, a new refactor report, and append a dated `PROJECT_LOG.md` entry.
- [x] Report before/after correctness and performance measurements with host and limits, inventory remaining full clones and why they remain, and run applicable formatting, Clippy, tests, snapshot/replay, and CLI checks.
- [x] Commit only authorized refactor changes on the current branch after review; do not push or merge.

## Acceptance

- Existing correctness contracts and adversarial regressions pass with preserved causal order, deterministic replay, atomic rollback, request semantics, and snapshot validation.
- A routine mutation no longer clones the complete world/scheduler/history payload; production snapshot serialization does not clone those payloads.
- Scheduler insert/remove and event validation work on the hot path are bounded by the changed items or indexed lookups; restore performs its full validation once.
- Before/after measurements use the same workload and environment, and explain measurement uncertainty. No performance claim is made beyond those results.
- Every remaining full clone is named with location, frequency, and reason. M2 behavior, public protocol, and accepted D-001–D-032 remain unchanged.
- Snapshot schema/rules are v3 because arrival task payloads now carry an explicit start-event ID; v1/v2 are explicitly rejected and no migration is attempted.
