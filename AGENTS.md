# Living World Engine — instructions for Codex and coding agents

**Current phase: authorized M1 implementation (2026-11-11), in progress.** The user authorized the M1 world-core milestone on branch `feat/m1-world-core`; M2 and later milestones remain out of scope and require separate authorization. Keep M0 design records distinct from implementation evidence, and report only checks actually run. Do not treat completion of M1 as authorization to start another milestone.

## Purpose and accepted boundaries

Living World Engine is an autonomous causal fantasy-world simulator, not an MMO at launch. NPCs act without a player, have their own needs and **limited knowledge**, and can change their plans. The engine alone validates and changes objective world state; clients, NPC planning and optional LLMs only propose actions. The player does not have privileged physics.

Do not violate accepted decisions D-001–D-032 in `docs/DECISIONS.md`. Critical invariants:
- D-020–D-023: persistent identities, composition, multigraph routes, travel duration, unique physical location, finite stocks, possession separate from ownership.
- D-024–D-025: goal ≠ intent ≠ request ≠ attempt ≠ outcome; long-running actions have partial effects and can be interrupted; canceled work cannot finish on stale timers.
- D-026–D-028: NPCs use private beliefs/needs to reason and invent plans, without relying on LLM calls for each step.
- D-029–D-031: interactions may be proposed freely, not restricted to an exhaustive menu; resolve them from supported properties/laws. "Unsupported by current model" is **not** "impossible in the world".
- D-032 (variant B): active world-law regimes can change through justified causal events, not arbitrary generated executable code or rewritten history.

The Old Crossing prototype is a **test scenario**, not a scripted quest with a mandatory bridge outcome.

## Read documents relevant to the task

- Purpose and accepted decisions: `docs/VISION.md`, `docs/DECISIONS.md`.
- Architecture/state and actions: `docs/ARCHITECTURE.md`, `docs/ENGINE_ARCHITECTURE.md`, and affected domain docs.
- Rust or repository changes: `docs/RUST_GUIDELINES.md`, `docs/REPOSITORY_STRUCTURE.md`.
- Prototype: `docs/PROTOTYPE_READINESS.md`, `docs/PROTOTYPE_SIMULATION_CONTRACTS.md`, `docs/OLD_CROSSING_PROTOTYPE_SPEC.md`.
- M0 baseline for the first simulator: `docs/M0_IMPLEMENTATION_CONTRACT.md`, `docs/M0_ACCEPTANCE_MATRIX.md`, `docs/M0_REVIEW.md`, `scenarios/old_crossing/fixture.v0.json`. These refine the prototype proposal without overriding D-001–D-032.
- Task procedure: `docs/ENGINEERING_WORKFLOW.md`; significant updates: `docs/PROJECT_LOG.md`.

Do not reread all specifications for a small typo. Accepted D-decisions outrank unapproved implementation sketches. Surface contradictory requirements rather than silently redefining them.

## Workflow

1. Identify whether work is concept-only, documentation, review, or **authorized implementation**. Never automatically start the next milestone.
2. For nontrivial changes, state target behavior, affected invariants and how the result will be tested. Make changes small and reviewable.
3. When Codex supports subagents, use them for **substantial separable tasks**: one can review architecture/contracts, another Rust correctness, another tests/determinism. The main agent integrates results and avoids concurrent writes to the same files. If subagents are unavailable, do the review directly and say so.
4. Distinguish **accepted**, **proposed**, **implemented** and **verified**. Do not invent test results or assert an unbuilt feature exists.
5. To change an accepted principle, document alternatives, seek an explicit decision, then add a new D-entry or supersede a previous one. Never erase history.
6. Update the relevant spec and `PROJECT_LOG.md` when material constraints or behavior actually change.

## Rust rules when implementation is authorized

- Use stable Rust, edition 2024; pin a tested toolchain when code begins.
- World changes must pass domain validation and an atomic commit boundary. No direct mutation by CLI, LLM, observer, persistence adapter or NPC planner.
- Explicit types/newtypes for IDs and units; checked arithmetic for stocks and time; use `Result` or typed outcomes for recoverable failures.
- Avoid `unsafe`; never `unwrap`/`expect` externally sourced data in production paths. Do not use `panic!` for an ordinary rejected action.
- Use deterministic simulation time, ordered scheduling and an owned seeded RNG. Never let OS clock, map iteration, network results or concurrent execution order change outcomes.
- Separate world facts, private NPC knowledge and diagnostic event logs.
- Do not introduce ECS, async runtimes, a database, HTTP API, LLM integration or extra crates without a demonstrated requirement.

## Tests, checks and review

The M1 Cargo workspace is established. Run checks relevant to changed Rust code:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`

Include adversarial tests for resource conservation, position uniqueness, interruptions, stale work, reproducibility, epistemic isolation and unsupported proposals. Report **actual** command results or blockers. For documentation-only work, review statuses, links and contradictions; Cargo commands do not apply yet.

### Code review rules

Flag any shortcut that creates/spends resources without cause, allows duplicate possessions/positions, finalizes interrupted work, gives NPCs omniscience, lets an LLM/client bypass validation, hardcodes narrative success, or collapses "unsupported" into "impossible". Prefer a small explicit law and an executable regression test over a global story flag.
