//! Deterministic simulation time, scheduled task ordering, and owned RNG state.

use serde::de::Error as DeError;
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use std::collections::{BTreeMap, BTreeSet};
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
#[serde(deny_unknown_fields)]
pub struct Scheduled<T> {
    pub due: SimMinute,
    pub sequence: Sequence,
    pub payload: T,
}

/// Serializable scheduler state. `tasks` are kept in canonical `(due, sequence)` order.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerState<T> {
    pub next_sequence: Sequence,
    pub tasks: Vec<Scheduled<T>>,
}

/// Borrowed canonical task sequence for persistence adapters that serialize queue fields directly.
pub(crate) struct SchedulerTasksRef<'a, T> {
    tasks: &'a BTreeMap<(SimMinute, Sequence), Scheduled<T>>,
}

impl<T: Serialize> Serialize for SchedulerTasksRef<'_, T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut seq = serializer.serialize_seq(Some(self.tasks.len()))?;
        for task in self.tasks.values() {
            seq.serialize_element(task)?;
        }
        seq.end()
    }
}

enum SchedulerUndo<T> {
    Inserted { due: SimMinute, sequence: Sequence },
    Removed(Scheduled<T>),
}

/// Exact queue operations needed to roll back one engine transaction.
pub(crate) struct SchedulerUndoLog<T> {
    initial_next_sequence: Sequence,
    operations: Vec<SchedulerUndo<T>>,
}

impl<T> SchedulerUndoLog<T> {
    pub(crate) fn new(initial_next_sequence: Sequence) -> Self {
        Self {
            initial_next_sequence,
            operations: Vec::new(),
        }
    }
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
    tasks: BTreeMap<(SimMinute, Sequence), Scheduled<T>>,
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
            tasks: BTreeMap::new(),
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
        self.tasks.insert((due, sequence), scheduled);
        self.next_sequence = next_sequence;
        Ok(sequence)
    }

    /// Returns the earliest task due at or before `target`, without removing it.
    pub fn peek_due_inclusive(&self, target: SimMinute) -> Option<&Scheduled<T>> {
        self.tasks
            .first_key_value()
            .map(|(_, task)| task)
            .filter(|task| task.due <= target)
    }

    pub(crate) const fn next_sequence(&self) -> Sequence {
        self.next_sequence
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Scheduled<T>> {
        self.tasks.values()
    }

    /// Removes and returns the earliest task due at or before `target`.
    pub fn pop_due_inclusive(&mut self, target: SimMinute) -> Option<Scheduled<T>> {
        if self.peek_due_inclusive(target).is_some() {
            self.tasks.pop_first().map(|(_, task)| task)
        } else {
            None
        }
    }

    /// Starts a caller-owned undo journal at the current allocator sequence.
    pub(crate) fn undo_log(&self) -> SchedulerUndoLog<T> {
        SchedulerUndoLog::new(self.next_sequence)
    }

    /// Schedules a task and records its exact key for a caller-owned transaction journal.
    pub(crate) fn schedule_logged(
        &mut self,
        now: SimMinute,
        due: SimMinute,
        payload: T,
        undo: &mut SchedulerUndoLog<T>,
    ) -> Result<Sequence, ScheduleError> {
        let sequence = self.schedule(now, due, payload)?;
        undo.operations
            .push(SchedulerUndo::Inserted { due, sequence });
        Ok(sequence)
    }

    /// Removes the earliest due task and records its exact value for rollback.
    pub(crate) fn pop_due_inclusive_logged(
        &mut self,
        target: SimMinute,
        undo: &mut SchedulerUndoLog<T>,
    ) -> Option<Scheduled<T>>
    where
        T: Clone,
    {
        let task = self.pop_due_inclusive(target)?;
        undo.operations.push(SchedulerUndo::Removed(task.clone()));
        Some(task)
    }

    /// Reverses the queue operations in `undo`, preserving task sequence IDs and allocator state.
    pub(crate) fn rollback(&mut self, mut undo: SchedulerUndoLog<T>) {
        for operation in undo.operations.drain(..).rev() {
            match operation {
                SchedulerUndo::Inserted { due, sequence } => {
                    self.tasks.remove(&(due, sequence));
                }
                SchedulerUndo::Removed(task) => {
                    self.tasks.insert((task.due, task.sequence), task);
                }
            }
        }
        self.next_sequence = undo.initial_next_sequence;
    }

    /// Returns a canonical serializable state. Payloads are cloned into the DTO.
    pub fn to_state(&self) -> SchedulerState<T>
    where
        T: Clone,
    {
        SchedulerState {
            next_sequence: self.next_sequence,
            tasks: self.tasks.values().cloned().collect(),
        }
    }

    /// Returns the canonical task sequence as a borrowed serializable view.
    pub(crate) fn tasks_ref(&self) -> SchedulerTasksRef<'_, T> {
        SchedulerTasksRef { tasks: &self.tasks }
    }

    /// Validates and restores scheduler state without changing any stored sequence values.
    pub fn from_state(now: SimMinute, state: SchedulerState<T>) -> Result<Self, RestoreError> {
        let mut seen_sequences = BTreeSet::new();
        let mut tasks = BTreeMap::new();
        for task in state.tasks {
            if task.due < now {
                return Err(RestoreError::DueBeforeNow);
            }
            if task.sequence >= state.next_sequence {
                return Err(RestoreError::SequenceNotBelowNext);
            }
            if !seen_sequences.insert(task.sequence) {
                return Err(RestoreError::DuplicateSequence);
            }
            tasks.insert((task.due, task.sequence), task);
        }

        Ok(Self {
            next_sequence: state.next_sequence,
            tasks,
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
#[serde(deny_unknown_fields)]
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

#[cfg(test)]
mod scheduler_transaction_tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::{Scheduler, SimMinute};

    fn minute(value: u64) -> SimMinute {
        SimMinute::new(value)
    }

    #[test]
    fn undo_replays_pop_insert_pop_in_reverse_and_restores_allocator() {
        let mut scheduler = Scheduler::new();
        let first = scheduler.schedule(minute(0), minute(2), "first").unwrap();
        scheduler.schedule(minute(0), minute(7), "later").unwrap();
        let before = scheduler.to_state();
        let mut undo = scheduler.undo_log();

        assert_eq!(
            scheduler
                .pop_due_inclusive_logged(minute(2), &mut undo)
                .unwrap()
                .sequence,
            first
        );
        let inserted = scheduler
            .schedule_logged(minute(0), minute(3), "inserted", &mut undo)
            .unwrap();
        assert_eq!(
            scheduler
                .pop_due_inclusive_logged(minute(3), &mut undo)
                .unwrap()
                .sequence,
            inserted
        );

        scheduler.rollback(undo);

        assert_eq!(scheduler.to_state(), before);
        assert_eq!(
            scheduler.schedule(minute(0), minute(4), "after rollback"),
            Ok(inserted)
        );
    }

    #[test]
    fn borrowed_scheduler_state_matches_owned_canonical_v2_shape() {
        let mut scheduler = Scheduler::new();
        scheduler.schedule(minute(0), minute(9), 27_u16).unwrap();
        scheduler.schedule(minute(0), minute(3), 14_u16).unwrap();

        let owned = serde_json::to_value(scheduler.to_state()).unwrap();
        let borrowed_tasks = serde_json::to_value(scheduler.tasks_ref()).unwrap();
        #[derive(serde::Serialize)]
        struct StateRef<'a> {
            next_sequence: super::Sequence,
            tasks: super::SchedulerTasksRef<'a, u16>,
        }
        let borrowed = serde_json::to_value(StateRef {
            next_sequence: scheduler.next_sequence(),
            tasks: scheduler.tasks_ref(),
        })
        .unwrap();

        assert_eq!(borrowed, owned);
        assert_eq!(borrowed_tasks, owned["tasks"]);
        assert_eq!(borrowed["tasks"][0]["payload"], 14);
        assert_eq!(borrowed["tasks"][1]["payload"], 27);
    }

    #[test]
    fn undo_journal_clones_only_the_popped_task_in_a_large_queue() {
        struct CloneProbe {
            id: usize,
            clones: Rc<Cell<usize>>,
        }

        impl Clone for CloneProbe {
            fn clone(&self) -> Self {
                self.clones.set(self.clones.get() + 1);
                Self {
                    id: self.id,
                    clones: Rc::clone(&self.clones),
                }
            }
        }

        const TASKS: usize = 10_000;
        let clones = Rc::new(Cell::new(0));
        let mut scheduler = Scheduler::new();
        for id in 0..TASKS {
            scheduler
                .schedule(
                    minute(0),
                    minute(5),
                    CloneProbe {
                        id,
                        clones: Rc::clone(&clones),
                    },
                )
                .unwrap();
        }
        let before = scheduler
            .iter()
            .map(|task| (task.due, task.sequence, task.payload.id))
            .collect::<Vec<_>>();
        let mut undo = scheduler.undo_log();

        let popped = scheduler
            .pop_due_inclusive_logged(minute(5), &mut undo)
            .unwrap();
        assert_eq!(popped.payload.id, 0);
        assert_eq!(clones.get(), 1);

        scheduler.rollback(undo);

        let after = scheduler
            .iter()
            .map(|task| (task.due, task.sequence, task.payload.id))
            .collect::<Vec<_>>();
        assert_eq!(after, before);
        assert_eq!(scheduler.next_sequence().value(), TASKS as u64);
        assert_eq!(clones.get(), 1);
    }
}
