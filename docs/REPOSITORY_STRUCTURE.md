# Структура репозитория

**Фактическое состояние M1, 2026-11-11.** Пользователь разрешил реализацию только M1. Структура ниже отражает существующую минимальную workspace; M2/M3 каталоги и модули не заводятся заранее. Архитектурные предложения не меняют D-001–D-032.

```text
Living-World-Engine/
├── AGENTS.md
├── Cargo.toml                    # workspace resolver 3
├── Cargo.lock                    # точные разрешённые версии зависимостей
├── rust-toolchain.toml           # 1.96.1, edition 2024
├── crates/
│   └── lwe-sim/
│       ├── Cargo.toml
│       ├── examples/
│       │   ├── old_crossing.rs   # минимальный runner/save-resume для M1
│       │   └── m1_perf.rs        # синтетические performance workloads
│       ├── src/
│       │   ├── lib.rs
│       │   ├── bootstrap.rs      # scenario-neutral start data and opaque provenance
│       │   ├── engine.rs         # публичный координатор заявок, времени и restore
│       │   ├── engine/
│       │   │   ├── changes.rs    # подготовленные и проверенные M1 изменения
│       │   │   ├── rules.rs      # правила перемещения и передачи possession
│       │   │   ├── state.rs      # состояние restore и borrowed snapshot view
│       │   │   ├── transaction.rs # журнал отмены затронутых изменений
│       │   │   ├── types.rs      # типы запросов, событий и задач
│       │   │   ├── validation.rs # restore-проверки и локальные индексы
│       │   │   └── tests.rs      # unit tests coordinator
│       │   ├── events.rs         # canonical JSONL и SHA-256
│       │   ├── fixture.rs        # reference fixture и её пассивные данные
│       │   ├── model.rs          # типизированные ID и world facts
│       │   ├── persistence.rs    # versioned snapshot и ordered JSONL traces
│       │   └── runtime.rs        # минуты, очередь, seeded RNG
│       └── tests/
│           ├── adversarial.rs
│           ├── contracts.rs
│           ├── m1_review_regressions.rs
│           ├── old_crossing.rs
│           ├── persistence.rs
│           └── runtime.rs
├── docs/
│   └── ...                       # требования, контракты, решения и обзоры
└── scenarios/
    └── old_crossing/
        ├── fixture.v0.json
        └── m1_demo.inputs.jsonl
```

Workspace содержит один crate `lwe-sim`; отдельного CLI crate нет. Runner — Cargo example над библиотекой и не меняет авторитетное состояние самостоятельно. На старте используются только `serde` с derive, `serde_json` и `sha2`; точные версии зафиксированы в Cargo.lock. Сеть, база данных, ECS, async runtime и LLM-интеграция не входят в M1. `m1_perf` измеряет локальные синтетические сценарии; он не является частью симуляции.

## Владение модулями

| Модуль | Ответственность M1 |
|---|---|
| `bootstrap` | общий world config, initial passive agent payloads и optional opaque scenario metadata |
| `model` | ID, сущности, позиции, маршруты, структуры, запасы и валидаторы фактов |
| `runtime` | игровая минута, очередь с устойчивой последовательностью, SplitMix64 v1 |
| `fixture` | strict Old Crossing v0 loader и адаптер к generic bootstrap |
| `engine` | публичный координатор; private submodules разделяют подготовку изменений, M1-правила, отменяемую транзакцию, restore и валидацию |
| `events` | стабильная сериализация JSONL и SHA-256-префикс журнала фактов |
| `persistence` | проверяемые snapshot, input trace, factual event log и diagnostics |
| `examples/old_crossing` | чтение аргументов, применение trace и отображение результатов |
| `examples/m1_perf` | повторяемые synthetic measurements handoff, очереди и restore |

Current snapshots use `lwe.snapshot.v3` / `lwe-m1-rules-v3`; scheduled arrivals contain an explicit causal `start_event_id`. Versions 1 and 2 are rejected without migration. The transition and measured before/after behavior are recorded in [M1_REFACTOR_REPORT.md](M1_REFACTOR_REPORT.md).

Поздние концепты (автономный выбор целей NPC, длительные работы, ремонт и причинное изменение законов) остаются вне этой структуры, пока не будет отдельно начат следующий этап. Не добавлять пустые каталоги или файлы ради будущей архитектуры.

## Тесты и запуск

Unit-тесты находятся рядом с модулями; интеграционные проверки — в `crates/lwe-sim/tests`. Сценарий и пример не предписывают сюжетный исход. Запуск: `cargo run -p lwe-sim --example old_crossing`; проверки: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.

Связанные документы: [ENGINE_ARCHITECTURE.md](ENGINE_ARCHITECTURE.md), [RUST_GUIDELINES.md](RUST_GUIDELINES.md), [M0_IMPLEMENTATION_CONTRACT.md](M0_IMPLEMENTATION_CONTRACT.md), [M1_REVIEW.md](M1_REVIEW.md).
