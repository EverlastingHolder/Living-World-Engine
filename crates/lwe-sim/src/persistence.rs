//! Versioned snapshots and ordered JSONL trace adapters.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::str;

use crate::engine::{
    DiagnosticRecord, Engine, EngineState, EngineTask, InputTraceRecord, WorldEvent,
};
use crate::events::{
    EVENT_LOG_ENCODING_VERSION, EVENT_LOG_HASH_ALGORITHM, encode_canonical_jsonl, sha256_hex,
};
use crate::fixture::{FixtureMetadata, PrivateBelief};
use crate::model::{RequestId, WorldState};
use crate::runtime::{Scheduled, SchedulerState, Sequence, SimMinute};

const SNAPSHOT_SCHEMA_VERSION: &str = "lwe.snapshot.v1";
pub const ENGINE_RULESET_VERSION: &str = "lwe-m1-rules-v1";

#[derive(Debug)]
pub enum SnapshotError {
    InvalidJson(String),
    UnsupportedSchemaVersion(String),
    UnsupportedRulesetVersion(String),
    UnsupportedEventEncoding(String),
    UnsupportedHashAlgorithm(String),
    UnsupportedM1ActiveWorks,
    FixtureMetadataMismatch,
    InputTraceCursorMismatch,
    EventCursorMismatch,
    EventPrefixHashMismatch,
    InvalidEventPrefix(String),
    EventEncoding(String),
    EngineRestore(String),
}

impl Display for SnapshotError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(message) => write!(formatter, "invalid snapshot JSON: {message}"),
            Self::UnsupportedSchemaVersion(version) => {
                write!(formatter, "unsupported snapshot schema version: {version}")
            }
            Self::UnsupportedRulesetVersion(version) => {
                write!(formatter, "unsupported engine ruleset version: {version}")
            }
            Self::UnsupportedEventEncoding(version) => {
                write!(formatter, "unsupported event log encoding: {version}")
            }
            Self::UnsupportedHashAlgorithm(algorithm) => {
                write!(
                    formatter,
                    "unsupported event log hash algorithm: {algorithm}"
                )
            }
            Self::UnsupportedM1ActiveWorks => {
                formatter.write_str("M1 snapshots cannot contain active work records")
            }
            Self::FixtureMetadataMismatch => {
                formatter.write_str("snapshot fixture metadata fields do not agree")
            }
            Self::InputTraceCursorMismatch => {
                formatter.write_str("snapshot input trace cursor does not match its prefix")
            }
            Self::EventCursorMismatch => {
                formatter.write_str("snapshot event cursor does not match its prefix")
            }
            Self::EventPrefixHashMismatch => {
                formatter.write_str("snapshot factual event prefix SHA-256 does not match")
            }
            Self::InvalidEventPrefix(message) => {
                write!(formatter, "invalid factual event prefix: {message}")
            }
            Self::EventEncoding(message) => {
                write!(
                    formatter,
                    "event or diagnostic JSONL encoding failed: {message}"
                )
            }
            Self::EngineRestore(message) => {
                write!(formatter, "snapshot world validation failed: {message}")
            }
        }
    }
}

impl Error for SnapshotError {}

#[derive(Debug)]
pub enum InputTraceError {
    InvalidLine { line: usize, message: String },
    Encoding(String),
}

impl InputTraceError {
    /// Returns the one-based line number for a decoding error.
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::InvalidLine { line, .. } => Some(*line),
            Self::Encoding(_) => None,
        }
    }
}

impl Display for InputTraceError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidLine { line, message } => {
                write!(formatter, "input trace line {line} is invalid: {message}")
            }
            Self::Encoding(message) => write!(formatter, "input trace encoding failed: {message}"),
        }
    }
}

impl Error for InputTraceError {}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SnapshotEnvelope {
    schema_version: String,
    fixture_schema_version: String,
    fixture_version: String,
    engine_ruleset_version: String,
    active_law_mode: String,
    now_minute: SimMinute,
    fixture_metadata: FixtureMetadata,
    world_facts: WorldState,
    agent_private_state: Vec<PrivateBelief>,
    active_works: Vec<Value>,
    scheduled_queue: Vec<Scheduled<EngineTask>>,
    next_sequence: Sequence,
    rng_algorithm_id: String,
    rng_state_hex: String,
    rng_draw_count: u64,
    request_ledger: std::collections::BTreeMap<RequestId, crate::engine::RequestRecord>,
    input_trace: Vec<InputTraceRecord>,
    input_trace_cursor: usize,
    diagnostics: Vec<DiagnosticRecord>,
    next_generated_lot_id: u64,
    event_log_encoding_version: String,
    event_log_hash_algorithm: String,
    event_log_cursor: usize,
    event_log_prefix_utf8: String,
    event_log_prefix_sha256: String,
}

impl SnapshotEnvelope {
    fn from_state(state: EngineState) -> Result<Self, SnapshotError> {
        if !state.fixture.initial_active_works.is_empty() {
            return Err(SnapshotError::UnsupportedM1ActiveWorks);
        }
        let event_bytes = encode_canonical_jsonl(&state.events)
            .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
        let event_log_prefix_utf8 = String::from_utf8(event_bytes)
            .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
        let fixture_schema_version = state.fixture.schema_version.clone();
        let fixture_version = state.fixture.fixture_version.clone();
        let active_law_mode = state.fixture.simulation.law_mode.clone();
        let agent_private_state = state.fixture.private_beliefs.clone();
        let input_trace_cursor = state.input_trace.len();
        let event_log_cursor = state.events.len();
        let event_log_prefix_sha256 = sha256_hex(event_log_prefix_utf8.as_bytes());

        Ok(Self {
            schema_version: SNAPSHOT_SCHEMA_VERSION.to_owned(),
            fixture_schema_version,
            fixture_version,
            engine_ruleset_version: ENGINE_RULESET_VERSION.to_owned(),
            active_law_mode,
            now_minute: state.now,
            fixture_metadata: state.fixture,
            world_facts: state.world,
            agent_private_state,
            active_works: Vec::new(),
            scheduled_queue: state.scheduled.tasks,
            next_sequence: state.scheduled.next_sequence,
            rng_algorithm_id: state.rng_algorithm_id,
            rng_state_hex: state.rng_state_hex,
            rng_draw_count: state.rng_draw_count,
            request_ledger: state.request_ledger,
            input_trace: state.input_trace,
            input_trace_cursor,
            diagnostics: state.diagnostics,
            next_generated_lot_id: state.next_generated_lot_id,
            event_log_encoding_version: EVENT_LOG_ENCODING_VERSION.to_owned(),
            event_log_hash_algorithm: EVENT_LOG_HASH_ALGORITHM.to_owned(),
            event_log_cursor,
            event_log_prefix_utf8,
            event_log_prefix_sha256,
        })
    }

    fn into_engine(self) -> Result<Engine, SnapshotError> {
        if self.schema_version != SNAPSHOT_SCHEMA_VERSION {
            return Err(SnapshotError::UnsupportedSchemaVersion(self.schema_version));
        }
        if self.engine_ruleset_version != ENGINE_RULESET_VERSION {
            return Err(SnapshotError::UnsupportedRulesetVersion(
                self.engine_ruleset_version,
            ));
        }
        if self.event_log_encoding_version != EVENT_LOG_ENCODING_VERSION {
            return Err(SnapshotError::UnsupportedEventEncoding(
                self.event_log_encoding_version,
            ));
        }
        if self.event_log_hash_algorithm != EVENT_LOG_HASH_ALGORITHM {
            return Err(SnapshotError::UnsupportedHashAlgorithm(
                self.event_log_hash_algorithm,
            ));
        }
        if !self.active_works.is_empty() || !self.fixture_metadata.initial_active_works.is_empty() {
            return Err(SnapshotError::UnsupportedM1ActiveWorks);
        }
        if self.fixture_schema_version != self.fixture_metadata.schema_version
            || self.fixture_version != self.fixture_metadata.fixture_version
            || self.active_law_mode != self.fixture_metadata.simulation.law_mode
            || self.agent_private_state != self.fixture_metadata.private_beliefs
            || self.active_works != self.fixture_metadata.initial_active_works
        {
            return Err(SnapshotError::FixtureMetadataMismatch);
        }
        if self.input_trace_cursor != self.input_trace.len() {
            return Err(SnapshotError::InputTraceCursorMismatch);
        }
        if self.event_log_cursor == 0 && !self.event_log_prefix_utf8.is_empty()
            || self.event_log_cursor > 0
                && (!self.event_log_prefix_utf8.ends_with('\n')
                    || self.event_log_prefix_utf8.contains('\r')
                    || self.event_log_prefix_utf8.starts_with('\u{FEFF}'))
        {
            return Err(SnapshotError::InvalidEventPrefix(
                "prefix must be empty or LF-terminated UTF-8 JSONL without BOM/CRLF".to_owned(),
            ));
        }
        if sha256_hex(self.event_log_prefix_utf8.as_bytes()) != self.event_log_prefix_sha256 {
            return Err(SnapshotError::EventPrefixHashMismatch);
        }

        let events = parse_event_prefix(&self.event_log_prefix_utf8)?;
        if events.len() != self.event_log_cursor {
            return Err(SnapshotError::EventCursorMismatch);
        }
        let canonical_bytes = encode_canonical_jsonl(&events)
            .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
        if canonical_bytes != self.event_log_prefix_utf8.as_bytes() {
            return Err(SnapshotError::InvalidEventPrefix(
                "records do not use canonical event JSONL encoding".to_owned(),
            ));
        }

        Engine::restore(EngineState {
            fixture: self.fixture_metadata,
            world: self.world_facts,
            now: self.now_minute,
            scheduled: SchedulerState {
                next_sequence: self.next_sequence,
                tasks: self.scheduled_queue,
            },
            rng_algorithm_id: self.rng_algorithm_id,
            rng_state_hex: self.rng_state_hex,
            rng_draw_count: self.rng_draw_count,
            request_ledger: self.request_ledger,
            input_trace: self.input_trace,
            events,
            diagnostics: self.diagnostics,
            next_generated_lot_id: self.next_generated_lot_id,
        })
        .map_err(|error| SnapshotError::EngineRestore(format!("{error:?}")))
    }
}

/// Serializes the complete current engine state into a strict versioned snapshot.
pub fn encode_snapshot(engine: &Engine) -> Result<String, SnapshotError> {
    let envelope = SnapshotEnvelope::from_state(engine.snapshot_state())?;
    serde_json::to_string(&envelope).map_err(|error| SnapshotError::InvalidJson(error.to_string()))
}

/// Restores an engine only after schema, trace, event prefix, and world checks pass.
pub fn decode_snapshot(input: &str) -> Result<Engine, SnapshotError> {
    let envelope: SnapshotEnvelope = serde_json::from_str(input)
        .map_err(|error| SnapshotError::InvalidJson(error.to_string()))?;
    envelope.into_engine()
}

/// Decodes an entire ordered operation trace before the caller mutates its engine.
pub fn decode_inputs_jsonl(input: &str) -> Result<Vec<InputTraceRecord>, InputTraceError> {
    input
        .lines()
        .enumerate()
        .map(|(index, line)| {
            serde_json::from_str::<InputTraceRecord>(line).map_err(|error| {
                InputTraceError::InvalidLine {
                    line: index + 1,
                    message: error.to_string(),
                }
            })
        })
        .collect()
}

/// Encodes the exact API operation trace recorded by the engine.
pub fn encode_inputs_jsonl(engine: &Engine) -> Result<String, InputTraceError> {
    let bytes = encode_canonical_jsonl(engine.input_trace())
        .map_err(|error| InputTraceError::Encoding(error.to_string()))?;
    String::from_utf8(bytes).map_err(|error| InputTraceError::Encoding(error.to_string()))
}

/// Encodes committed factual events only; rejected/unsupported outcomes are diagnostics.
pub fn encode_events_jsonl(engine: &Engine) -> Result<String, SnapshotError> {
    let bytes = encode_canonical_jsonl(engine.events())
        .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
    String::from_utf8(bytes).map_err(|error| SnapshotError::EventEncoding(error.to_string()))
}

/// Encodes recorded outcomes without exposing private NPC beliefs.
pub fn encode_diagnostics_jsonl(engine: &Engine) -> Result<String, SnapshotError> {
    let bytes = encode_canonical_jsonl(engine.diagnostics())
        .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
    String::from_utf8(bytes).map_err(|error| SnapshotError::EventEncoding(error.to_string()))
}

fn parse_event_prefix(prefix: &str) -> Result<Vec<WorldEvent>, SnapshotError> {
    if prefix.is_empty() {
        return Ok(Vec::new());
    }
    let Some(records) = prefix.strip_suffix('\n') else {
        return Err(SnapshotError::InvalidEventPrefix(
            "nonempty prefix must end with LF".to_owned(),
        ));
    };
    let lines = records.split('\n').collect::<Vec<_>>();
    if let Some((index, _)) = lines.iter().enumerate().find(|(_, line)| line.is_empty()) {
        return Err(SnapshotError::InvalidEventPrefix(format!(
            "line {} is empty",
            index + 1
        )));
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            serde_json::from_str::<WorldEvent>(line).map_err(|error| {
                SnapshotError::InvalidEventPrefix(format!("line {}: {error}", index + 1))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{SnapshotError, parse_event_prefix};

    #[test]
    fn event_prefix_parser_rejects_empty_middle_records_with_line_number() {
        let error = parse_event_prefix("{}\n\n{}\n").unwrap_err();
        assert!(
            matches!(error, SnapshotError::InvalidEventPrefix(message) if message.contains("line 2"))
        );
    }
}
