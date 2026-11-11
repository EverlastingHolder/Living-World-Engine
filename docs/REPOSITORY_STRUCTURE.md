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
│       │   └── old_crossing.rs   # минимальный runner/save-resume для M1
│       ├── src/
│       │   ├── lib.rs
│       │   ├── bootstrap.rs      # scenario-neutral start data and opaque provenance
│       │   ├── engine.rs         # авторитетные переходы, заявки и события
│       │   ├── events.rs         # canonical JSONL и SHA-256
│       │   ├── fixture.rs        # reference fixture и её пассивные данные
│       │   ├── model.rs          # типизированные ID и world facts
│       │   ├── persistence.rs    # versioned snapshot и ordered JSONL traces
│       │   └── runtime.rs        # минуты, очередь, seeded RNG
│       └── tests/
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

Workspace содержит один crate `lwe-sim`; отдельного CLI crate нет. Runner — Cargo example над библиотекой и не меняет авторитетное состояние самостоятельно. На старте используются только `serde` с derive, `serde_json` и `sha2`; точные версии зафиксированы в Cargo.lock. Сеть, база данных, ECS, async runtime и LLM-интеграция не входят в M1.

## Владение модулями

| Модуль | Ответственность M1 |
|---|---|
| `bootstrap` | общий world config, initial passive agent payloads и optional opaque scenario metadata |
| `model` | ID, сущности, позиции, маршруты, структуры, запасы и валидаторы фактов |
| `runtime` | игровая минута, очередь с устойчивой последовательностью, SplitMix64 v1 |
| `fixture` | strict Old Crossing v0 loader и адаптер к generic bootstrap |
| `engine` | авторитетная проверка заявок, переходы состояния и упорядоченные события |
| `events` | стабильная сериализация JSONL и SHA-256-префикс журнала фактов |
| `persistence` | проверяемые snapshot, input trace, factual event log и diagnostics |
| `examples/old_crossing` | чтение аргументов, применение trace и отображение результатов |

Поздние концепты (автономный выбор целей NPC, длительные работы, ремонт и причинное изменение законов) остаются вне этой структуры, пока не будет отдельно начат следующий этап. Не добавлять пустые каталоги или файлы ради будущей архитектуры.

## Тесты и запуск

Unit-тесты находятся рядом с модулями; интеграционные проверки — в `crates/lwe-sim/tests`. Сценарий и пример не предписывают сюжетный исход. Запуск: `cargo run -p lwe-sim --example old_crossing`; проверки: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.

Связанные документы: [ENGINE_ARCHITECTURE.md](ENGINE_ARCHITECTURE.md), [RUST_GUIDELINES.md](RUST_GUIDELINES.md), [M0_IMPLEMENTATION_CONTRACT.md](M0_IMPLEMENTATION_CONTRACT.md), [M1_REVIEW.md](M1_REVIEW.md).
