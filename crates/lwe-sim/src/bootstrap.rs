//! Scenario-neutral inputs for constructing the authoritative simulation core.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{ActorId, WorldState};
use crate::runtime::SimMinute;

/// Generic simulation settings needed to start an authoritative world.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorldConfig {
    pub start_minute: SimMinute,
    pub baseline_law_mode: String,
    pub rng_algorithm_id: String,
    pub rng_state_hex: String,
    pub rng_draw_count: u64,
}

/// Opaque per-actor private data. M1 stores and restores it without interpreting it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPrivateState {
    pub agents: BTreeMap<ActorId, Value>,
}

/// Immutable scenario provenance kept outside the generic engine configuration.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioMetadata {
    pub scenario_id: String,
    pub schema_version: String,
    pub version: String,
    /// Opaque JSON retained as supplied; the world core does not interpret it.
    pub payload: Value,
}

/// Initial passive data and optional source-scenario provenance.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BootstrapMetadata {
    pub initial_agent_private_state: AgentPrivateState,
    pub scenario_metadata: Option<ScenarioMetadata>,
}

/// Validated world facts and generic runtime settings used to initialize an engine.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorldBootstrap {
    pub world: WorldState,
    pub config: WorldConfig,
    pub metadata: BootstrapMetadata,
}
