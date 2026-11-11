# M1 restore decoder optimization report

**Status:** implementation, comparative benchmark, and final verification complete.

## Scope and behavior

Restore now deserializes valid v3 snapshots directly into the typed envelope, avoiding the intermediate generic JSON tree. If typed decoding fails, a minimal header probe preserves explicit unsupported-version error precedence. Event-prefix validation reuses a line buffer, and restore validation uses borrowed lookup keys where possible. Duplicate known fields remain rejected. Snapshot bytes, `canonical-jsonl-v1` hashing, schema `lwe.snapshot.v3`, and rules `lwe-m1-rules-v3` are unchanged.

The changes preserve strict validation and the existing restore boundary. They add no schema migration, dependency, M2 behavior, or NPC AI.

## Comparable timings

Release measurements used a clean archive of baseline `a2375b4511372f69d80a075a116d24aeaa8e87ed` and the optimized source worktree. The identical harness source was copied into both (`SHA-256 6e3d142761c13f7996a0633915129f4170d764796e45a9e22e6ea3b477b3d0a8`). Environment: Apple M1, macOS 27.2 arm64, Rust 1.96.1. Both variants were built offline before measurement, with separate clean target directories, then run sequentially. Fixture setup, snapshot encoding, digest checks, and correctness assertions were outside the timed decode; each case used two warmups and seven measured `decode_snapshot` calls.

All nine before/after snapshots matched exactly in byte length and SHA-256. Medians and observed sample ranges are in milliseconds:

| Workload | Snapshot bytes | Before | After | Speedup |
|---|---:|---:|---:|---:|
| Pending tasks: 100 | 75,444 | 1.040 (0.904–1.091) | 0.458 (0.440–0.487) | 2.27× |
| Pending tasks: 1,000 | 734,246 | 4.958 (4.152–5.952) | 3.018 (2.667–3.433) | 1.64× |
| Pending tasks: 5,000 | 3,666,246 | 18.947 (18.825–19.082) | 8.798 (8.596–8.874) | 2.15× |
| Pending tasks: 10,000 | 7,331,248 | 38.534 (38.365–38.627) | 18.373 (18.090–18.819) | 2.10× |
| Pending tasks: 20,000 | 14,671,248 | 78.589 (78.433–79.465) | 38.569 (37.994–39.011) | 2.04× |
| Events: 200 | 185,928 | 1.556 (1.527–1.587) | 0.914 (0.907–0.930) | 1.70× |
| Events: 1,000 | 925,131 | 7.913 (7.765–8.047) | 4.741 (4.710–4.920) | 1.67× |
| Events: 2,000 | 1,851,132 | 16.525 (16.207–16.962) | 9.702 (9.551–9.883) | 1.70× |
| Events: 5,000 | 4,632,132 | 42.185 (41.929–42.547) | 25.033 (24.876–25.092) | 1.69× |

The synthetic workload shows faster restore across these tested queue and event sizes. It does not establish a universal performance ratio for other snapshot shapes or machines. An instrumented baseline stage profile is available separately in [stage-profile.md](benchmarks/m1-restore-optimization/stage-profile.md); its stage timings are diagnostic and are not comparable to this uninstrumented table.

## Artifacts and reproduction

- [Before raw samples](benchmarks/m1-restore-optimization/before.txt) — SHA-256 `cdd1a046e1defffd0bc2a1b10eb08b744b84448fe4b4b93d810a097a8913f9c2`.
- [After raw samples](benchmarks/m1-restore-optimization/after.txt) — SHA-256 `d008f1d22f3ac9a5a6117ceb628d7b7c250d6c67d2d6425d28ba4c9697b9f4c3`.
- Benchmark source: [`restore_perf.rs`](../crates/lwe-sim/examples/restore_perf.rs).

Build both worktrees with the same pinned toolchain and distinct empty target directories, then run each release binary sequentially. The commands used were:

```sh
PATH=<Rust 1.96.1 toolchain bin>:$PATH CARGO_TARGET_DIR=<baseline-target> cargo build --offline --release --example restore_perf
PATH=<Rust 1.96.1 toolchain bin>:$PATH CARGO_TARGET_DIR=<optimized-target> cargo build --offline --release --example restore_perf
<baseline-target>/release/examples/restore_perf > before.raw.txt
<optimized-target>/release/examples/restore_perf > after.raw.txt
```

The target directories were separate and clean; the two binaries ran sequentially on the same machine. The checked-in raw files contain synthetic case sizes, snapshot byte counts and hashes, medians, and all seven samples. No private fixture data is included.

## Correctness and verification

- All nine benchmark snapshots had identical before/after byte counts and SHA-256 digests.
- Focused restore regressions passed, including duplicate top-level and nested field rejection, unsupported-version precedence, malformed event prefix rejection, and valid round-trip coverage.
- Focused suites passed: 27 library unit tests, 13 persistence tests, and 10 restore-optimization tests. A read-only review reported no regression findings.
- Final checks passed on Rust 1.96.1: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` (**109 passed, 0 failed**: 27 unit, 16 adversarial, 14 contracts, 7 example arguments, 10 review regressions, 13 persistence, 10 restore optimization, 12 runtime; helper and doctest targets had 0 tests). `git diff --check` passed.
- The Old Crossing CLI smoke check saved and resumed a v3 snapshot at T=120, with three factual events and matching factual prefix hash/world state. The CLI records one additional `AdvanceTo(120)` input in the resumed trace; the smoke result does not claim byte-identical input traces.

These checks establish behavior for the tested contracts and snapshots; they do not claim new snapshot compatibility or validate deferred M2 behavior.
