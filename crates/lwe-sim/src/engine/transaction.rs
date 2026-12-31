use super::*;
use crate::runtime::SchedulerUndoLog;

pub(super) enum EngineUndo {
    Knowledge {
        actor_id: ActorId,
        previous_len: Option<usize>,
    },
    StructureCondition {
        id: crate::model::StructureId,
        previous: u16,
    },
    ActorPosition {
        actor_id: ActorId,
        previous: Position,
    },
    StockLot {
        lot_id: StockLotId,
        previous: Option<StockLot>,
    },
    RequestStatus {
        request_id: RequestId,
        previous: RequestStatus,
    },
}

pub(super) struct AdvanceJournal {
    messages: BTreeMap<RequestId, Message>,
    repairs: BTreeMap<crate::model::StructureId, RepairWork>,
    grants: BTreeMap<StockLotId, ConsumptionGrant>,
    pub(super) scheduler: SchedulerUndoLog<EngineTask>,
    now: SimMinute,
    rng: SplitMix64,
    next_event_sequence: u64,
    next_generated_lot_id: u64,
    events_len: usize,
    diagnostics_len: usize,
    input_trace_len: usize,
    pub(super) undo: Vec<EngineUndo>,
    pub(super) appended_event_ids: Vec<EventId>,
}

impl AdvanceJournal {
    pub(super) fn new(engine: &Engine) -> Self {
        Self {
            messages: engine.messages.clone(),
            repairs: engine.repairs.clone(),
            grants: engine.consumption_grants.clone(),
            scheduler: engine.scheduled.undo_log(),
            now: engine.now,
            rng: engine.rng,
            next_event_sequence: engine.next_event_sequence,
            next_generated_lot_id: engine.next_generated_lot_id,
            events_len: engine.events.len(),
            diagnostics_len: engine.diagnostics.len(),
            input_trace_len: engine.input_trace.len(),
            undo: Vec::new(),
            appended_event_ids: Vec::new(),
        }
    }

    pub(super) fn rollback(self, engine: &mut Engine) {
        for undo in self.undo.into_iter().rev() {
            match undo {
                EngineUndo::Knowledge {
                    actor_id,
                    previous_len,
                } => match previous_len {
                    Some(len) => {
                        if let Some(records) = engine.knowledge.get_mut(&actor_id) {
                            records.truncate(len);
                        }
                    }
                    None => {
                        engine.knowledge.remove(&actor_id);
                    }
                },
                EngineUndo::StructureCondition { id, previous } => {
                    let _ = engine
                        .world
                        .replace_structure_condition_for_engine(&id, previous);
                }
                EngineUndo::ActorPosition { actor_id, previous } => {
                    let _ = engine
                        .world
                        .replace_actor_position_for_engine(&actor_id, previous);
                }
                EngineUndo::StockLot { lot_id, previous } => {
                    engine.world.restore_stock_lot_for_engine(&lot_id, previous);
                }
                EngineUndo::RequestStatus {
                    request_id,
                    previous,
                } => {
                    if let Some(record) = engine.request_ledger.get_mut(&request_id) {
                        record.status = previous;
                    }
                }
            }
        }
        engine.messages = self.messages;
        engine.repairs = self.repairs;
        engine.consumption_grants = self.grants;
        engine.scheduled.rollback(self.scheduler);
        for event_id in self.appended_event_ids {
            engine.event_index.remove(&event_id);
        }
        engine.events.truncate(self.events_len);
        engine.diagnostics.truncate(self.diagnostics_len);
        engine.input_trace.truncate(self.input_trace_len);
        engine.now = self.now;
        engine.rng = self.rng;
        engine.next_event_sequence = self.next_event_sequence;
        engine.next_generated_lot_id = self.next_generated_lot_id;
    }
}
