//! Strict, lossless loading of the Old Crossing reference fixture.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bootstrap::{
    AgentPrivateState, BootstrapMetadata, ScenarioMetadata, WorldBootstrap, WorldConfig,
};
use crate::model::{
    Actor, ActorId, ActorKind, ActorMetadata, HistoricalMinute, Location, LocationId, Position,
    ResourceId, Route, StockLot, Structure, StructureId, WorldState, WorldValidationError,
};
use crate::runtime::SimMinute;

const SCHEMA_VERSION: &str = "lwe.old_crossing.fixture.v0";
const FIXTURE_VERSION: &str = "0.1.0";
const RNG_ALGORITHM: &str = "splitmix64_v1";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SimulationConfig {
    pub start_minute: SimMinute,
    pub common_snapshot_minute: SimMinute,
    pub first_branch_input_minute: SimMinute,
    pub comparison_end_minute: SimMinute,
    pub clock_unit: String,
    pub law_mode: String,
    pub rng_algorithm: String,
    pub rng_state_hex_at_t0: String,
    pub rng_draws_at_t0: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PrivateBelief {
    pub owner_id: ActorId,
    pub subject_id: String,
    pub predicate: String,
    pub value: Value,
    pub source_kind: String,
    pub source_id: String,
    pub observed_at_minute: HistoricalMinute,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PrehistoryRecord {
    pub id: String,
    pub at_minute: HistoricalMinute,
    pub kind: String,
    pub target_id: String,
    pub cause: String,
    pub condition_before: u16,
    pub condition_after: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairCalibration {
    pub subject_id: StructureId,
    pub stage_count: u16,
    pub checkpoint_minutes: u16,
    pub checkpoints_per_stage: u16,
    pub wood_cost_per_checkpoint: Vec<u64>,
    pub condition_gain_per_checkpoint: u16,
    pub condition_threshold_to_start_next_stage: u16,
    pub max_condition: u16,
    pub work_requires_actor_present: bool,
}

/// Initial data preserved independently from any future agent reasoning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fixture {
    schema_version: String,
    fixture_version: String,
    status: String,
    simulation: SimulationConfig,
    world: WorldState,
    private_beliefs: Vec<PrivateBelief>,
    prehistory: Vec<PrehistoryRecord>,
    repair_calibration: RepairCalibration,
    expected_initial_totals_assert_only: BTreeMap<ResourceId, u64>,
    initial_active_works: Vec<Value>,
    initial_scheduled_external_commands: Vec<Value>,
}

impl Fixture {
    pub fn from_json_str(input: &str) -> Result<Self, FixtureError> {
        let raw: RawFixture = serde_json::from_str(input).map_err(FixtureError::InvalidJson)?;
        Self::try_from(raw)
    }

    pub fn schema_version(&self) -> &str {
        &self.schema_version
    }

    pub fn fixture_version(&self) -> &str {
        &self.fixture_version
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn simulation(&self) -> &SimulationConfig {
        &self.simulation
    }

    pub fn world(&self) -> &WorldState {
        &self.world
    }

    pub fn private_beliefs(&self) -> &[PrivateBelief] {
        &self.private_beliefs
    }

    pub fn prehistory(&self) -> &[PrehistoryRecord] {
        &self.prehistory
    }

    pub fn repair_calibration(&self) -> &RepairCalibration {
        &self.repair_calibration
    }

    pub fn expected_initial_totals_assert_only(&self) -> &BTreeMap<ResourceId, u64> {
        &self.expected_initial_totals_assert_only
    }

    pub fn initial_active_works(&self) -> &[Value] {
        &self.initial_active_works
    }

    pub fn initial_scheduled_external_commands(&self) -> &[Value] {
        &self.initial_scheduled_external_commands
    }

    /// Converts the strict Old Crossing v0 fixture into generic bootstrap data.
    /// Scenario-specific source fields are retained as opaque metadata; the core
    /// uses only world facts, generic clock/law/RNG settings, and initial private data.
    pub fn into_bootstrap(self) -> Result<WorldBootstrap, FixtureError> {
        let mut beliefs_by_actor: BTreeMap<ActorId, Vec<PrivateBelief>> = BTreeMap::new();
        for belief in &self.private_beliefs {
            beliefs_by_actor
                .entry(belief.owner_id.clone())
                .or_default()
                .push(belief.clone());
        }
        let agents = beliefs_by_actor
            .into_iter()
            .map(|(actor_id, beliefs)| {
                serde_json::to_value(beliefs)
                    .map(|payload| (actor_id, payload))
                    .map_err(FixtureError::PrivateStateSerialization)
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let initial_agent_private_state = AgentPrivateState { agents };
        let scenario_metadata = ScenarioMetadata {
            scenario_id: "old_crossing".to_owned(),
            schema_version: self.schema_version,
            version: self.fixture_version,
            payload: serde_json::json!({
                "status": self.status,
                "scenario_simulation": {
                    "common_snapshot_minute": self.simulation.common_snapshot_minute,
                    "first_branch_input_minute": self.simulation.first_branch_input_minute,
                    "comparison_end_minute": self.simulation.comparison_end_minute,
                    "clock_unit": self.simulation.clock_unit,
                },
                "initial_private_beliefs": self.private_beliefs,
                "prehistory": self.prehistory,
                "repair_calibration": self.repair_calibration,
                "expected_initial_totals_assert_only": self.expected_initial_totals_assert_only,
                "initial_active_works": self.initial_active_works,
                "initial_scheduled_external_commands": self.initial_scheduled_external_commands,
            }),
        };
        Ok(WorldBootstrap {
            world: self.world,
            config: WorldConfig {
                start_minute: self.simulation.start_minute,
                baseline_law_mode: self.simulation.law_mode,
                rng_algorithm_id: self.simulation.rng_algorithm,
                rng_state_hex: self.simulation.rng_state_hex_at_t0,
                rng_draw_count: self.simulation.rng_draws_at_t0,
            },
            metadata: BootstrapMetadata {
                initial_agent_private_state,
                scenario_metadata: Some(scenario_metadata),
            },
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFixture {
    schema_version: String,
    fixture_version: String,
    status: String,
    simulation: SimulationConfig,
    locations: Vec<Location>,
    routes: Vec<Route>,
    structures: Vec<Structure>,
    actors: Vec<RawActor>,
    stock_lots: Vec<StockLot>,
    initial_private_beliefs: Vec<PrivateBelief>,
    prehistory: Vec<PrehistoryRecord>,
    repair_calibration: RepairCalibration,
    expected_initial_totals_assert_only: BTreeMap<ResourceId, u64>,
    initial_active_works: Vec<Value>,
    initial_scheduled_external_commands: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawActor {
    id: ActorId,
    name: String,
    kind: ActorKind,
    location_id: LocationId,
    role_hint: String,
    initial_interest_tags: Vec<String>,
    autonomous_decisions: bool,
}

impl TryFrom<RawFixture> for Fixture {
    type Error = FixtureError;

    fn try_from(raw: RawFixture) -> Result<Self, Self::Error> {
        if raw.schema_version != SCHEMA_VERSION || raw.fixture_version != FIXTURE_VERSION {
            return Err(FixtureError::UnsupportedFixtureVersion);
        }
        if raw.simulation.clock_unit != "game_minute"
            || raw.simulation.rng_algorithm != RNG_ALGORITHM
            || raw.simulation.rng_state_hex_at_t0.len() != 16
            || u64::from_str_radix(&raw.simulation.rng_state_hex_at_t0, 16).is_err()
        {
            return Err(FixtureError::InvalidSimulationConfig);
        }
        if raw.simulation.start_minute.value() != 0
            || raw.simulation.common_snapshot_minute.value()
                >= raw.simulation.first_branch_input_minute.value()
            || raw.simulation.comparison_end_minute.value()
                < raw.simulation.first_branch_input_minute.value()
        {
            return Err(FixtureError::InvalidSimulationConfig);
        }
        if !raw.initial_active_works.is_empty() {
            return Err(FixtureError::UnsupportedInitialWork);
        }
        if !raw.initial_scheduled_external_commands.is_empty() {
            return Err(FixtureError::UnsupportedInitialExternalCommand);
        }

        let actors = raw
            .actors
            .into_iter()
            .map(|actor| Actor {
                id: actor.id,
                name: actor.name,
                kind: actor.kind,
                position: Position::AtLocation(actor.location_id),
                metadata: ActorMetadata {
                    role_hint: actor.role_hint,
                    initial_interest_tags: actor.initial_interest_tags,
                    autonomous_decisions: actor.autonomous_decisions,
                },
            })
            .collect();
        let world = WorldState::from_parts(
            raw.locations,
            raw.routes,
            raw.structures,
            actors,
            raw.stock_lots,
        )
        .map_err(FixtureError::InvalidWorld)?;
        world
            .validate_m1_stock_participants()
            .map_err(FixtureError::InvalidWorld)?;

        for belief in &raw.initial_private_beliefs {
            if !world.actors().contains_key(&belief.owner_id) {
                return Err(FixtureError::InvalidPrivateBeliefOwner);
            }
        }
        if !world
            .structures()
            .contains_key(&raw.repair_calibration.subject_id)
            || raw.repair_calibration.wood_cost_per_checkpoint.len()
                != usize::from(raw.repair_calibration.checkpoints_per_stage)
        {
            return Err(FixtureError::InvalidRepairCalibration);
        }
        for record in &raw.prehistory {
            if record.at_minute.value() >= 0 {
                return Err(FixtureError::InvalidPrehistoryTime);
            }
        }
        for belief in &raw.initial_private_beliefs {
            if belief.observed_at_minute.value() > 0 {
                return Err(FixtureError::InvalidBeliefTime);
            }
        }
        for (resource, expected) in &raw.expected_initial_totals_assert_only {
            if world.total_quantity(resource) != Some(*expected) {
                return Err(FixtureError::InitialTotalsMismatch(resource.clone()));
            }
        }

        Ok(Self {
            schema_version: raw.schema_version,
            fixture_version: raw.fixture_version,
            status: raw.status,
            simulation: raw.simulation,
            world,
            private_beliefs: raw.initial_private_beliefs,
            prehistory: raw.prehistory,
            repair_calibration: raw.repair_calibration,
            expected_initial_totals_assert_only: raw.expected_initial_totals_assert_only,
            initial_active_works: raw.initial_active_works,
            initial_scheduled_external_commands: raw.initial_scheduled_external_commands,
        })
    }
}

pub fn parse_fixture(input: &str) -> Result<Fixture, FixtureError> {
    Fixture::from_json_str(input)
}

pub fn load_old_crossing_v0() -> Result<Fixture, FixtureError> {
    parse_fixture(include_str!(
        "../../../scenarios/old_crossing/fixture.v0.json"
    ))
}

#[derive(Debug)]
pub enum FixtureError {
    InvalidJson(serde_json::Error),
    UnsupportedFixtureVersion,
    InvalidSimulationConfig,
    UnsupportedInitialWork,
    UnsupportedInitialExternalCommand,
    InvalidWorld(WorldValidationError),
    InvalidPrivateBeliefOwner,
    InvalidPrehistoryTime,
    InvalidBeliefTime,
    InvalidRepairCalibration,
    InitialTotalsMismatch(ResourceId),
    PrivateStateSerialization(serde_json::Error),
}

impl std::fmt::Display for FixtureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(error) => write!(formatter, "fixture JSON is invalid: {error}"),
            Self::UnsupportedFixtureVersion => {
                formatter.write_str("fixture schema or fixture version is unsupported")
            }
            Self::InvalidSimulationConfig => {
                formatter.write_str("fixture simulation settings are invalid")
            }
            Self::UnsupportedInitialWork => {
                formatter.write_str("M1 does not support initial active work records")
            }
            Self::UnsupportedInitialExternalCommand => {
                formatter.write_str("M1 does not support initial scheduled external commands")
            }
            Self::InvalidWorld(error) => write!(formatter, "fixture world is invalid: {error:?}"),
            Self::InvalidPrivateBeliefOwner => {
                formatter.write_str("fixture belief owner is not an actor")
            }
            Self::InvalidPrehistoryTime => formatter.write_str("prehistory must precede T=0"),
            Self::InvalidBeliefTime => formatter.write_str("belief timestamp cannot be after T=0"),
            Self::InvalidRepairCalibration => formatter.write_str("repair calibration is invalid"),
            Self::InitialTotalsMismatch(resource) => {
                write!(
                    formatter,
                    "fixture total does not match stock lots for {}",
                    resource.as_str()
                )
            }
            Self::PrivateStateSerialization(error) => {
                write!(
                    formatter,
                    "fixture private state cannot be encoded: {error}"
                )
            }
        }
    }
}

impl std::error::Error for FixtureError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidJson(error) | Self::PrivateStateSerialization(error) => Some(error),
            _ => None,
        }
    }
}
