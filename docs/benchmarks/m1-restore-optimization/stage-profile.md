# M1 restore stage profile

This is an instrumented baseline profile from clean source revision
`a2375b4511372f69d80a075a116d24aeaa8e87ed`. The profile separates stages for
diagnosis; it is **not** the comparable before/after timing series. Instrumented
stage totals must not be added to the fair public-decode measurements.

## Environment and method

- Apple M1, macOS 27.2 arm64; Rust 1.96.1, release profile.
- Workloads come from `crates/lwe-sim/examples/m1_perf.rs`; snapshot creation,
  encoding and assertions were outside the decode timer.
- Two warmups and seven measured repetitions. Stage measurements were buffered
  and emitted after timing. The clean baseline source was instrumented only in a
  temporary copy; the worktree source was not instrumented for this profile.

## Queue snapshot

- 5,000 pending tasks; 3,666,246 bytes.
- Snapshot SHA-256: `9ee2687c775d4cf0e159a8791679387d3c9383f6d3827af73138aa2d1e8a1807`.
- Full decode median: 19.063 ms.

| Stage | Median |
|---|---:|
| JSON `Value` parse | 10.2372 ms |
| Typed conversion | 5.2641 ms |
| Raw-prefix SHA-256 | 0.0032 ms |
| Event JSONL parse | 0.0003 ms |
| Canonical encode and compare | 0.0003 ms |
| `Engine::restore` | 3.4670 ms |
| World validation | 0.0032 ms |
| Bootstrap validation | 0.0011 ms |
| Scheduler validation | 0.6276 ms |
| Input trace validation | 1.4555 ms |
| Pending request validation | 1.3382 ms |
| Transit validation | 0.0133 ms |
| Event validation | 0.0128 ms |
| Allocator validation | 0.0105 ms |
| Index build | 0.0004 ms |

## Event snapshot

- 2,000 events; 1,851,132 bytes.
- Snapshot SHA-256: `7488d9de1c67a69dbc1410e11f1e8a58b072d9762fe63bd4f0c1293e98a1d382`.
- Full decode median: 15.834 ms.

| Stage | Median |
|---|---:|
| JSON `Value` parse | 4.9394 ms |
| Typed conversion | 2.4884 ms |
| Raw-prefix SHA-256 | 1.3473 ms |
| Event JSONL parse | 0.8165 ms |
| Canonical encode and compare | 4.1590 ms |
| `Engine::restore` | 2.0313 ms |
| World validation | 0.1525 ms |
| Bootstrap validation | 0.1568 ms |
| Scheduler validation | 0.0005 ms |
| Input trace validation | 0.3976 ms |
| Pending request validation | 0.0111 ms |
| Transit validation | 0.1087 ms |
| Event validation | 1.1020 ms |
| Allocator validation | 0.0915 ms |
| Index build | 0.0154 ms |

These profiles show where this implementation spent time for these two
synthetic snapshots. They do not establish a universal restore bottleneck.
Comparable public `decode_snapshot` timings and semantic digests are reported
separately in [the optimization report](../../M1_RESTORE_OPTIMIZATION_REPORT.md).
