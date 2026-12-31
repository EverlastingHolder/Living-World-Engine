use super::*;

/// Persistence DTO. Public loading goes through the persistence adapter, then `restore` validates it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EngineState {
    pub knowledge: BTreeMap<ActorId, Vec<KnowledgeRecord>>,
    pub messages: BTreeMap<RequestId, Message>,
    pub repairs: BTreeMap<crate::model::StructureId, RepairWork>,
    pub grants: BTreeMap<StockLotId, ConsumptionGrant>,
    pub bootstrap: WorldBootstrap,
    pub agent_private_state: AgentPrivateState,
    pub world: WorldState,
    pub now: SimMinute,
    pub scheduled: SchedulerState<EngineTask>,
    pub rng_algorithm_id: String,
    pub rng_state_hex: String,
    pub rng_draw_count: u64,
    pub request_ledger: BTreeMap<RequestId, RequestRecord>,
    pub input_trace: Vec<InputTraceRecord>,
    pub events: Vec<WorldEvent>,
    pub next_event_sequence: u64,
    pub diagnostics: Vec<DiagnosticRecord>,
    pub next_generated_lot_id: u64,
}

/// Borrowed snapshot view used by persistence without cloning the world or history.
#[derive(Serialize)]
pub(crate) struct EngineStateRef<'a> {
    pub knowledge: &'a BTreeMap<ActorId, Vec<KnowledgeRecord>>,
    pub messages: &'a BTreeMap<RequestId, Message>,
    pub repairs: &'a BTreeMap<crate::model::StructureId, RepairWork>,
    pub grants: &'a BTreeMap<StockLotId, ConsumptionGrant>,
    pub bootstrap: &'a WorldBootstrap,
    pub agent_private_state: &'a AgentPrivateState,
    pub world: &'a WorldState,
    pub now: SimMinute,
    pub scheduled_queue: SchedulerTasksRef<'a, EngineTask>,
    pub next_sequence: Sequence,
    pub rng_algorithm_id: &'static str,
    pub rng_state_hex: String,
    pub rng_draw_count: u64,
    pub request_ledger: &'a BTreeMap<RequestId, RequestRecord>,
    pub input_trace: &'a [InputTraceRecord],
    pub events: &'a [WorldEvent],
    pub next_event_sequence: u64,
    pub diagnostics: &'a [DiagnosticRecord],
    pub next_generated_lot_id: u64,
}

impl Engine {
    pub(crate) fn snapshot_ref(&self) -> EngineStateRef<'_> {
        EngineStateRef {
            knowledge: &self.knowledge,
            messages: &self.messages,
            repairs: &self.repairs,
            grants: &self.consumption_grants,
            bootstrap: &self.bootstrap,
            agent_private_state: &self.agent_private_state,
            world: &self.world,
            now: self.now,
            scheduled_queue: self.scheduled.tasks_ref(),
            next_sequence: self.scheduled.next_sequence(),
            rng_algorithm_id: RNG_ALGORITHM_ID,
            rng_state_hex: format!("{:016X}", self.rng.state()),
            rng_draw_count: self.rng.draw_count(),
            request_ledger: &self.request_ledger,
            input_trace: &self.input_trace,
            events: &self.events,
            next_event_sequence: self.next_event_sequence,
            diagnostics: &self.diagnostics,
            next_generated_lot_id: self.next_generated_lot_id,
        }
    }

    #[cfg(test)]
    pub(crate) fn snapshot_state(&self) -> EngineState {
        EngineState {
            knowledge: self.knowledge.clone(),
            messages: self.messages.clone(),
            repairs: self.repairs.clone(),
            grants: self.consumption_grants.clone(),
            bootstrap: self.bootstrap.clone(),
            agent_private_state: self.agent_private_state.clone(),
            world: self.world.clone(),
            now: self.now,
            scheduled: self.scheduled.to_state(),
            rng_algorithm_id: RNG_ALGORITHM_ID.to_owned(),
            rng_state_hex: format!("{:016X}", self.rng.state()),
            rng_draw_count: self.rng.draw_count(),
            request_ledger: self.request_ledger.clone(),
            input_trace: self.input_trace.clone(),
            events: self.events.clone(),
            next_event_sequence: self.next_event_sequence,
            diagnostics: self.diagnostics.clone(),
            next_generated_lot_id: self.next_generated_lot_id,
        }
    }

    pub(crate) fn restore(state: EngineState) -> Result<Self, EngineError> {
        if state.rng_algorithm_id != RNG_ALGORITHM_ID
            || state.rng_state_hex.len() != 16
            || !state
                .rng_state_hex
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(EngineError::InvalidRngState);
        }
        state.world.validate().map_err(EngineError::InvalidWorld)?;
        state
            .world
            .validate_m1_stock_participants()
            .map_err(EngineError::InvalidWorld)?;
        validate_bootstrap(&state.bootstrap)?;
        validate_agent_private_state(&state.agent_private_state, &state.world)?;
        let scheduled = Scheduler::from_state(state.now, state.scheduled)
            .map_err(EngineError::SchedulerRestore)?;
        validate_input_trace(
            &state.input_trace,
            state.bootstrap.config.start_minute,
            state.now,
            &state.request_ledger,
        )?;
        validate_pending_requests(&state.request_ledger, &scheduled)?;
        validate_transit_tasks(
            &state.world,
            &scheduled,
            &state.request_ledger,
            &state.events,
        )?;
        validate_events(
            &state.events,
            &state.request_ledger,
            &state.world,
            state.now,
        )?;
        validate_event_allocator(state.next_event_sequence, &state.events, &scheduled)?;
        // Reconstruct historical facts through the same authoritative rules used at runtime.
        // Opaque M1 private extensions have no input representation and remain independent.
        let mut replay = Engine::from_bootstrap(state.bootstrap.clone())?;
        for record in &state.input_trace {
            replay
                .apply_input_record(record.clone())
                .map_err(|_| EngineError::InvalidInputTrace)?;
        }
        if replay.knowledge != state.knowledge
            || replay.messages != state.messages
            || replay.repairs != state.repairs
            || replay.consumption_grants != state.grants
            || replay.now != state.now
            || replay.world != state.world
            || replay.scheduled.next_sequence() != scheduled.next_sequence()
            || !replay.scheduled.iter().eq(scheduled.iter())
            || replay.request_ledger != state.request_ledger
            || replay.events != state.events
            || replay.diagnostics != state.diagnostics
            || replay.input_trace != state.input_trace
            || replay.next_event_sequence != state.next_event_sequence
            || replay.next_generated_lot_id != state.next_generated_lot_id
            || format!("{:016X}", replay.rng.state()) != state.rng_state_hex
            || replay.rng.draw_count() != state.rng_draw_count
        {
            return Err(EngineError::InvalidEventLog);
        }
        let rng_state = u64::from_str_radix(&state.rng_state_hex, 16)
            .map_err(|_| EngineError::InvalidRngState)?;
        let event_index = state
            .events
            .iter()
            .enumerate()
            .map(|(index, event)| (event.id, index))
            .collect();
        Ok(Self {
            knowledge: state.knowledge,
            messages: state.messages,
            repairs: state.repairs,
            consumption_grants: state.grants,
            bootstrap: state.bootstrap,
            agent_private_state: state.agent_private_state,
            world: state.world,
            now: state.now,
            scheduled,
            rng: SplitMix64::from_state(rng_state, state.rng_draw_count),
            request_ledger: state.request_ledger,
            input_trace: state.input_trace,
            events: state.events,
            event_index,
            next_event_sequence: state.next_event_sequence,
            diagnostics: state.diagnostics,
            next_generated_lot_id: state.next_generated_lot_id,
        })
    }
}
