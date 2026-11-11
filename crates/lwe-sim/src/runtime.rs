//! Deterministic simulation time, scheduled task ordering, and owned RNG state.

use serde::de::Error as DeError;
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt::{Display, Formatter};

/// An absolute simulation time in whole in-world minutes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct SimMinute(u64);

impl SimMinute {
    /// Creates a simulation minute value.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the underlying number of minutes.
    pub const fn value(self) -> u64 {
        self.0
    }

    /// Adds minutes without wrapping.
    pub const fn checked_add(self, minutes: u64) -> Option<Self> {
        match self.0.checked_add(minutes) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }
}

/// A globally increasing insertion order assigned by a [`Scheduler`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct Sequence(u64);

impl Sequence {
    /// Creates a sequence value, primarily for restoring serialized state.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the underlying sequence number.
    pub const fn value(self) -> u64 {
        self.0
    }

    /// Adds to this sequence without wrapping.
    pub const fn checked_add(self, amount: u64) -> Option<Self> {
        match self.0.checked_add(amount) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }
}

/// A scheduled payload with its stable time and insertion ordering key.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Scheduled<T> {
    pub due: SimMinute,
    pub sequence: Sequence,
    pub payload: T,
}

/// Serializable scheduler state. `tasks` are kept in canonical `(due, sequence)` order.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SchedulerState<T> {
    pub next_sequence: Sequence,
    pub tasks: Vec<Scheduled<T>>,
}

/// Errors while scheduling a task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleError {
    DueBeforeNow,
    SequenceOverflow,
}

impl Display for ScheduleError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DueBeforeNow => formatter.write_str("scheduled due time is before now"),
            Self::SequenceOverflow => formatter.write_str("scheduler sequence overflow"),
        }
    }
}

impl Error for ScheduleError {}

/// Errors found while validating restored scheduler state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RestoreError {
    DueBeforeNow,
    DuplicateSequence,
    SequenceNotBelowNext,
}

impl Display for RestoreError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DueBeforeNow => formatter.write_str("restored task is due before now"),
            Self::DuplicateSequence => formatter.write_str("duplicate restored sequence"),
            Self::SequenceNotBelowNext => {
                formatter.write_str("restored task sequence is not below next sequence")
            }
        }
    }
}

impl Error for RestoreError {}

/// Stable ordered queue for runtime payloads. The engine owns time advancement and dispatch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scheduler<T> {
    next_sequence: Sequence,
    tasks: Vec<Scheduled<T>>,
}

impl<T> Default for Scheduler<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Scheduler<T> {
    /// Creates an empty scheduler whose first insertion sequence is zero.
    pub const fn new() -> Self {
        Self {
            next_sequence: Sequence::new(0),
            tasks: Vec::new(),
        }
    }

    /// Schedules a payload and returns its stable insertion sequence.
    ///
    /// The due time may equal `now`, but may not precede it. Sequence overflow is rejected
    /// before the queue or next sequence is changed.
    pub fn schedule(
        &mut self,
        now: SimMinute,
        due: SimMinute,
        payload: T,
    ) -> Result<Sequence, ScheduleError> {
        if due < now {
            return Err(ScheduleError::DueBeforeNow);
        }

        let sequence = self.next_sequence;
        let next_sequence = sequence
            .checked_add(1)
            .ok_or(ScheduleError::SequenceOverflow)?;
        let scheduled = Scheduled {
            due,
            sequence,
            payload,
        };
        let insertion_index = self
            .tasks
            .binary_search_by_key(&(due, sequence), |task| (task.due, task.sequence))
            .unwrap_or_else(|index| index);

        self.tasks.insert(insertion_index, scheduled);
        self.next_sequence = next_sequence;
        Ok(sequence)
    }

    /// Returns the earliest task due at or before `target`, without removing it.
    pub fn peek_due_inclusive(&self, target: SimMinute) -> Option<&Scheduled<T>> {
        self.tasks.first().filter(|task| task.due <= target)
    }

    /// Removes and returns the earliest task due at or before `target`.
    pub fn pop_due_inclusive(&mut self, target: SimMinute) -> Option<Scheduled<T>> {
        if self.tasks.first().is_some_and(|task| task.due <= target) {
            Some(self.tasks.remove(0))
        } else {
            None
        }
    }

    /// Returns a canonical serializable state. Payloads are cloned into the DTO.
    pub fn to_state(&self) -> SchedulerState<T>
    where
        T: Clone,
    {
        SchedulerState {
            next_sequence: self.next_sequence,
            tasks: self.tasks.clone(),
        }
    }

    /// Validates and restores scheduler state without changing any stored sequence values.
    pub fn from_state(now: SimMinute, mut state: SchedulerState<T>) -> Result<Self, RestoreError> {
        let mut seen_sequences = Vec::with_capacity(state.tasks.len());
        for task in &state.tasks {
            if task.due < now {
                return Err(RestoreError::DueBeforeNow);
            }
            if task.sequence >= state.next_sequence {
                return Err(RestoreError::SequenceNotBelowNext);
            }
            if seen_sequences.contains(&task.sequence) {
                return Err(RestoreError::DuplicateSequence);
            }
            seen_sequences.push(task.sequence);
        }
        state.tasks.sort_by_key(|task| (task.due, task.sequence));

        Ok(Self {
            next_sequence: state.next_sequence,
            tasks: state.tasks,
        })
    }
}

/// Identifier for the deterministic non-cryptographic RNG algorithm used by the fixture.
pub const RNG_ALGORITHM_ID: &str = "splitmix64_v1";

const SPLITMIX64_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX64_MIX_1: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX64_MIX_2: u64 = 0x94D0_49BB_1331_11EB;

/// Owned SplitMix64 state with an explicit draw count for snapshots and replay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SplitMix64 {
    state: u64,
    draw_count: u64,
}

/// Error while advancing the RNG.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RngError {
    DrawCountOverflow,
}

impl Display for RngError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DrawCountOverflow => formatter.write_str("RNG draw count overflow"),
        }
    }
}

impl Error for RngError {}

impl SplitMix64 {
    /// Creates an RNG from its serialized internal state and draw count.
    pub const fn from_state(state: u64, draw_count: u64) -> Self {
        Self { state, draw_count }
    }

    /// Returns the internal state before the next draw.
    pub const fn state(self) -> u64 {
        self.state
    }

    /// Returns the number of completed draws.
    pub const fn draw_count(self) -> u64 {
        self.draw_count
    }

    /// Returns the state as 16 uppercase hexadecimal digits for JSON snapshots.
    pub fn state_hex(self) -> String {
        format!("{:016X}", self.state)
    }

    /// Advances the generator and returns the next 64-bit value.
    ///
    /// State arithmetic wraps as specified by SplitMix64. The draw counter uses checked
    /// arithmetic; on overflow, neither the state nor counter changes.
    pub fn next_u64(&mut self) -> Result<u64, RngError> {
        let next_draw_count = self
            .draw_count
            .checked_add(1)
            .ok_or(RngError::DrawCountOverflow)?;
        let next_state = self.state.wrapping_add(SPLITMIX64_GAMMA);
        let mut mixed = next_state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(SPLITMIX64_MIX_1);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(SPLITMIX64_MIX_2);
        let output = mixed ^ (mixed >> 31);

        self.state = next_state;
        self.draw_count = next_draw_count;
        Ok(output)
    }
}

#[derive(Deserialize, Serialize)]
struct SplitMix64Snapshot {
    rng_algorithm_id: String,
    rng_state_hex: String,
    rng_draw_count: u64,
}

impl Serialize for SplitMix64 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        SplitMix64Snapshot {
            rng_algorithm_id: RNG_ALGORITHM_ID.to_owned(),
            rng_state_hex: self.state_hex(),
            rng_draw_count: self.draw_count,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SplitMix64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let snapshot = SplitMix64Snapshot::deserialize(deserializer)?;
        if snapshot.rng_algorithm_id != RNG_ALGORITHM_ID {
            return Err(D::Error::custom(format!(
                "unsupported RNG algorithm `{}`",
                snapshot.rng_algorithm_id
            )));
        }
        if snapshot.rng_state_hex.len() != 16
            || !snapshot
                .rng_state_hex
                .as_bytes()
                .iter()
                .all(u8::is_ascii_hexdigit)
        {
            return Err(D::Error::custom(
                "RNG state must be exactly 16 hexadecimal digits",
            ));
        }
        let state = u64::from_str_radix(&snapshot.rng_state_hex, 16).map_err(D::Error::custom)?;

        Ok(Self::from_state(state, snapshot.rng_draw_count))
    }
}
