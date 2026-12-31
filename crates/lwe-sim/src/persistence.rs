//! Versioned snapshots and ordered JSONL trace adapters.

use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::error::Error;
use std::fmt;
use std::fmt::{Display, Formatter};

use crate::bootstrap::{AgentPrivateState, WorldBootstrap};
use crate::engine::{
    DiagnosticRecord, Engine, EngineState, EngineStateRef, EngineTask, InputTraceRecord, WorldEvent,
};
use crate::events::{
    EVENT_LOG_ENCODING_VERSION, EVENT_LOG_HASH_ALGORITHM, encode_canonical_jsonl,
    is_canonical_jsonl_record, sha256_hex,
};
use crate::model::{RequestId, WorldState};
use crate::runtime::{Scheduled, SchedulerState, Sequence, SimMinute};

const SNAPSHOT_SCHEMA_VERSION: &str = "lwe.snapshot.v4";
pub const ENGINE_RULESET_VERSION: &str = "lwe-m2-rules-v4";

#[derive(Debug)]
pub enum SnapshotError {
    InvalidJson(String),
    UnsupportedSchemaVersion(String),
    UnsupportedRulesetVersion(String),
    UnsupportedEventEncoding(String),
    UnsupportedHashAlgorithm(String),
    UnsupportedM1ActiveWorks,
    BootstrapMismatch,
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
            Self::BootstrapMismatch => {
                formatter.write_str("snapshot runtime settings do not match their bootstrap")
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotEnvelope {
    schema_version: String,
    engine_ruleset_version: String,
    bootstrap: WorldBootstrap,
    now_minute: SimMinute,
    world_facts: WorldState,
    agent_private_state: AgentPrivateState,
    knowledge:
        std::collections::BTreeMap<crate::model::ActorId, Vec<crate::engine::KnowledgeRecord>>,
    messages: std::collections::BTreeMap<RequestId, crate::engine::Message>,
    active_works: std::collections::BTreeMap<crate::model::StructureId, crate::engine::RepairWork>,
    consumption_grants:
        std::collections::BTreeMap<crate::model::StockLotId, crate::engine::ConsumptionGrant>,
    scheduled_queue: Vec<Scheduled<EngineTask>>,
    next_sequence: Sequence,
    rng_algorithm_id: String,
    rng_state_hex: String,
    rng_draw_count: u64,
    request_ledger: std::collections::BTreeMap<RequestId, crate::engine::RequestRecord>,
    input_trace: Vec<InputTraceRecord>,
    input_trace_cursor: usize,
    diagnostics: Vec<DiagnosticRecord>,
    next_event_sequence: u64,
    next_generated_lot_id: u64,
    event_log_encoding_version: String,
    event_log_hash_algorithm: String,
    event_log_cursor: usize,
    event_log_prefix_utf8: String,
    event_log_prefix_sha256: String,
}

/// Minimal fallback used only when typed snapshot decoding fails. It preserves
/// the public error precedence for old or future schema versions without
/// materializing the snapshot as a `serde_json::Value`.
struct SnapshotSchemaHeader {
    schema_version: Option<HeaderValue>,
}

enum HeaderValue {
    String(String),
    Other,
}

impl<'de> Deserialize<'de> for HeaderValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct HeaderValueVisitor;

        impl<'de> Visitor<'de> for HeaderValueVisitor {
            type Value = HeaderValue;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON value")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HeaderValue::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HeaderValue::String(value))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HeaderValue::Other)
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HeaderValue::Other)
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HeaderValue::Other)
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HeaderValue::Other)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HeaderValue::Other)
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                while sequence.next_element::<IgnoredAny>()?.is_some() {}
                Ok(HeaderValue::Other)
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(HeaderValue::Other)
            }
        }

        deserializer.deserialize_any(HeaderValueVisitor)
    }
}

impl<'de> Deserialize<'de> for SnapshotSchemaHeader {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct SnapshotSchemaHeaderVisitor;

        impl<'de> Visitor<'de> for SnapshotSchemaHeaderVisitor {
            type Value = SnapshotSchemaHeader;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a snapshot JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut schema_version = None;
                let mut saw_schema_version = false;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "schema_version" {
                        if saw_schema_version {
                            return Err(de::Error::duplicate_field("schema_version"));
                        }
                        saw_schema_version = true;
                        schema_version = Some(map.next_value::<HeaderValue>()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(SnapshotSchemaHeader { schema_version })
            }
        }

        deserializer.deserialize_map(SnapshotSchemaHeaderVisitor)
    }
}

#[derive(Serialize)]
struct SnapshotEnvelopeRef<'a> {
    schema_version: &'static str,
    engine_ruleset_version: &'static str,
    bootstrap: &'a WorldBootstrap,
    now_minute: SimMinute,
    world_facts: &'a WorldState,
    agent_private_state: &'a AgentPrivateState,
    knowledge:
        &'a std::collections::BTreeMap<crate::model::ActorId, Vec<crate::engine::KnowledgeRecord>>,
    messages: &'a std::collections::BTreeMap<RequestId, crate::engine::Message>,
    active_works:
        &'a std::collections::BTreeMap<crate::model::StructureId, crate::engine::RepairWork>,
    consumption_grants:
        &'a std::collections::BTreeMap<crate::model::StockLotId, crate::engine::ConsumptionGrant>,
    scheduled_queue: crate::runtime::SchedulerTasksRef<'a, EngineTask>,
    next_sequence: Sequence,
    rng_algorithm_id: &'static str,
    rng_state_hex: String,
    rng_draw_count: u64,
    request_ledger: &'a std::collections::BTreeMap<RequestId, crate::engine::RequestRecord>,
    input_trace: &'a [InputTraceRecord],
    input_trace_cursor: usize,
    diagnostics: &'a [DiagnosticRecord],
    next_event_sequence: u64,
    next_generated_lot_id: u64,
    event_log_encoding_version: &'static str,
    event_log_hash_algorithm: &'static str,
    event_log_cursor: usize,
    event_log_prefix_utf8: String,
    event_log_prefix_sha256: String,
}

impl SnapshotEnvelope {
    fn from_state(state: EngineStateRef<'_>) -> Result<SnapshotEnvelopeRef<'_>, SnapshotError> {
        let event_bytes = encode_canonical_jsonl(state.events)
            .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
        let event_log_prefix_utf8 = String::from_utf8(event_bytes)
            .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
        let input_trace_cursor = state.input_trace.len();
        let event_log_cursor = state.events.len();
        let event_log_prefix_sha256 = sha256_hex(event_log_prefix_utf8.as_bytes());
        if state.rng_algorithm_id != state.bootstrap.config.rng_algorithm_id {
            return Err(SnapshotError::BootstrapMismatch);
        }

        Ok(SnapshotEnvelopeRef {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            engine_ruleset_version: ENGINE_RULESET_VERSION,
            bootstrap: state.bootstrap,
            now_minute: state.now,
            world_facts: state.world,
            agent_private_state: state.agent_private_state,
            knowledge: state.knowledge,
            messages: state.messages,
            active_works: state.repairs,
            consumption_grants: state.grants,
            scheduled_queue: state.scheduled_queue,
            next_sequence: state.next_sequence,
            rng_algorithm_id: state.rng_algorithm_id,
            rng_state_hex: state.rng_state_hex,
            rng_draw_count: state.rng_draw_count,
            request_ledger: state.request_ledger,
            input_trace: state.input_trace,
            input_trace_cursor,
            diagnostics: state.diagnostics,
            next_event_sequence: state.next_event_sequence,
            next_generated_lot_id: state.next_generated_lot_id,
            event_log_encoding_version: EVENT_LOG_ENCODING_VERSION,
            event_log_hash_algorithm: EVENT_LOG_HASH_ALGORITHM,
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
        if self.input_trace_cursor != self.input_trace.len() {
            return Err(SnapshotError::InputTraceCursorMismatch);
        }
        if self.rng_algorithm_id != self.bootstrap.config.rng_algorithm_id {
            return Err(SnapshotError::BootstrapMismatch);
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

        Engine::restore(EngineState {
            knowledge: self.knowledge,
            messages: self.messages,
            repairs: self.active_works,
            grants: self.consumption_grants,
            bootstrap: self.bootstrap,
            agent_private_state: self.agent_private_state,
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
            next_event_sequence: self.next_event_sequence,
            diagnostics: self.diagnostics,
            next_generated_lot_id: self.next_generated_lot_id,
        })
        .map_err(|error| SnapshotError::EngineRestore(format!("{error:?}")))
    }
}

/// Serializes the complete current engine state into a strict versioned snapshot.
pub fn encode_snapshot(engine: &Engine) -> Result<String, SnapshotError> {
    let envelope = SnapshotEnvelope::from_state(engine.snapshot_ref())?;
    serde_json::to_string(&envelope).map_err(|error| SnapshotError::InvalidJson(error.to_string()))
}

/// Restores an engine only after schema, trace, event prefix, and world checks pass.
pub fn decode_snapshot(input: &str) -> Result<Engine, SnapshotError> {
    match serde_json::from_str::<SnapshotEnvelope>(input) {
        Ok(envelope) => envelope.into_engine(),
        Err(error) => {
            if let Ok(header) = serde_json::from_str::<SnapshotSchemaHeader>(input) {
                match header.schema_version {
                    Some(HeaderValue::String(version)) if version != SNAPSHOT_SCHEMA_VERSION => {
                        return Err(SnapshotError::UnsupportedSchemaVersion(version));
                    }
                    Some(HeaderValue::String(_)) => {}
                    Some(HeaderValue::Other) | None => {
                        return Err(SnapshotError::InvalidJson(
                            "snapshot is missing string field schema_version".to_owned(),
                        ));
                    }
                }
            }
            Err(SnapshotError::InvalidJson(error.to_string()))
        }
    }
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
    if let Some((index, _)) = records
        .split('\n')
        .enumerate()
        .find(|(_, line)| line.is_empty())
    {
        return Err(SnapshotError::InvalidEventPrefix(format!(
            "line {} is empty",
            index + 1
        )));
    }

    let mut events = Vec::new();
    let mut canonical_scratch = Vec::new();
    for (index, line) in records.split('\n').enumerate() {
        let event = serde_json::from_str::<WorldEvent>(line).map_err(|error| {
            SnapshotError::InvalidEventPrefix(format!("line {}: {error}", index + 1))
        })?;
        let is_canonical =
            is_canonical_jsonl_record(&event, line.as_bytes(), &mut canonical_scratch)
                .map_err(|error| SnapshotError::EventEncoding(error.to_string()))?;
        if !is_canonical {
            return Err(SnapshotError::InvalidEventPrefix(
                "records do not use canonical event JSONL encoding".to_owned(),
            ));
        }
        events.push(event);
    }
    Ok(events)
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

    #[test]
    fn event_prefix_parser_rejects_reordered_object_keys() {
        let canonical = concat!(
            "{\"actor_id\":null,\"at_minute\":0,\"id\":0,",
            "\"kind\":{\"travel_started\":{\"arrival_minute\":10,",
            "\"destination\":\"F\",\"origin\":\"A\",\"route_id\":\"ROUTE_AF\"}},",
            "\"origin\":\"actor_action\",\"parent_event_ids\":[],\"request_id\":null}"
        );
        let first_and_rest = canonical
            .strip_prefix('{')
            .expect("event object starts with an opening brace")
            .strip_suffix('}')
            .expect("event object ends with a closing brace");
        let (first, rest) = first_and_rest
            .split_once(',')
            .expect("event has multiple top-level fields");
        let reordered = format!("{{{rest},{first}}}\n");

        assert!(parse_event_prefix(&format!("{canonical}\n")).is_ok());
        assert!(matches!(
            parse_event_prefix(&reordered),
            Err(SnapshotError::InvalidEventPrefix(message))
                if message.contains("canonical event JSONL")
        ));
    }
}
