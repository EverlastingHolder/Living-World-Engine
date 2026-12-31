//! Authoritative simulation engine coordinator.

mod changes;
mod knowledge;
mod repair;
mod rules;
mod state;
mod stock;
#[cfg(test)]
mod tests;
mod transaction;
mod types;
mod validation;

use changes::{ChangeError, TransitArrivalTask, ValidatedChange};
pub(crate) use knowledge::Message;
pub use knowledge::{KnowledgeRecord, KnowledgeSource};
pub(crate) use repair::ConsumptionGrant;
pub use repair::{RepairStatus, RepairWork};
use rules::{TransferPayload, TravelPayload};
pub(crate) use state::{EngineState, EngineStateRef};
use transaction::{AdvanceJournal, EngineUndo};
pub use types::{
    CausalOrigin, DiagnosticRecord, Disposition, EngineError, EventId, InputTraceRecord,
    OperationResolution, SubmitOutcome, WorldEvent, WorldEventKind,
};
pub(crate) use types::{EngineTask, RequestRecord, RequestStatus};
use validation::{
    validate_agent_private_state, validate_bootstrap, validate_event_allocator, validate_events,
    validate_input_trace, validate_pending_requests, validate_transit_tasks,
};

use std::collections::BTreeMap;

use crate::bootstrap::{AgentPrivateState, WorldBootstrap};
use crate::fixture::Fixture;
use crate::model::{
    ActorId, Position, ProposedInteraction, RequestId, RouteId, StockLot, StockLotId, WorldState,
};
use crate::runtime::{
    RNG_ALGORITHM_ID, Scheduler, SchedulerState, SchedulerTasksRef, Sequence, SimMinute, SplitMix64,
};
use serde::{Deserialize, Serialize};

pub struct Engine {
    bootstrap: WorldBootstrap,
    agent_private_state: AgentPrivateState,
    world: WorldState,
    now: SimMinute,
    scheduled: Scheduler<EngineTask>,
    rng: SplitMix64,
    request_ledger: BTreeMap<RequestId, RequestRecord>,
    input_trace: Vec<InputTraceRecord>,
    events: Vec<WorldEvent>,
    event_index: BTreeMap<EventId, usize>,
    next_event_sequence: u64,
    diagnostics: Vec<DiagnosticRecord>,
    next_generated_lot_id: u64,
    repairs: BTreeMap<crate::model::StructureId, RepairWork>,
    consumption_grants: BTreeMap<StockLotId, ConsumptionGrant>,
    knowledge: BTreeMap<ActorId, Vec<KnowledgeRecord>>,
    messages: BTreeMap<RequestId, Message>,
}

impl Engine {
    pub fn new(fixture: Fixture) -> Result<Self, EngineError> {
        Self::from_bootstrap(
            fixture
                .into_bootstrap()
                .map_err(|_| EngineError::InvalidBootstrap)?,
        )
    }

    pub fn from_bootstrap(bootstrap: WorldBootstrap) -> Result<Self, EngineError> {
        let world = bootstrap.world.clone();
        validate_bootstrap(&bootstrap)?;
        let rng_seed = u64::from_str_radix(&bootstrap.config.rng_state_hex, 16)
            .map_err(|_| EngineError::InvalidRngState)?;
        let rng_draw_count = bootstrap.config.rng_draw_count;
        let start_minute = bootstrap.config.start_minute;
        let agent_private_state = bootstrap.metadata.initial_agent_private_state.clone();
        Ok(Self {
            now: start_minute,
            bootstrap,
            agent_private_state,
            world,
            scheduled: Scheduler::new(),
            rng: SplitMix64::from_state(rng_seed, rng_draw_count),
            request_ledger: BTreeMap::new(),
            input_trace: Vec::new(),
            events: Vec::new(),
            event_index: BTreeMap::new(),
            next_event_sequence: 0,
            diagnostics: Vec::new(),
            next_generated_lot_id: 0,
            repairs: BTreeMap::new(),
            consumption_grants: BTreeMap::new(),
            knowledge: BTreeMap::new(),
            messages: BTreeMap::new(),
        })
    }

    pub fn now(&self) -> SimMinute {
        self.now
    }

    pub fn world(&self) -> &WorldState {
        &self.world
    }

    pub fn agent_private_state(&self) -> &AgentPrivateState {
        &self.agent_private_state
    }

    pub fn events(&self) -> &[WorldEvent] {
        &self.events
    }

    pub fn diagnostics(&self) -> &[DiagnosticRecord] {
        &self.diagnostics
    }

    pub fn input_trace(&self) -> &[InputTraceRecord] {
        &self.input_trace
    }

    /// Reapplies a recorded control input, including deterministic request-ID conflicts.
    pub fn apply_input_record(&mut self, record: InputTraceRecord) -> Result<(), EngineError> {
        match record {
            InputTraceRecord::Submit(proposal) => match self.submit(proposal) {
                Ok(_) | Err(EngineError::RequestIdConflict) => Ok(()),
                Err(error) => Err(error),
            },
            InputTraceRecord::AdvanceTo(target) => self.advance_to(target),
        }
    }

    /// Records and proposes one externally supplied interaction.
    pub fn submit(&mut self, proposal: ProposedInteraction) -> Result<SubmitOutcome, EngineError> {
        if proposal.request_id.as_str().trim().is_empty() {
            return Err(EngineError::EmptyRequestId);
        }
        if let Some(existing) = self.request_ledger.get(&proposal.request_id) {
            self.input_trace
                .push(InputTraceRecord::Submit(proposal.clone()));
            if existing.proposal != proposal {
                let record = DiagnosticRecord {
                    at_minute: self.now,
                    request_id: proposal.request_id.clone(),
                    disposition: None,
                    actor_feedback: "The repeated request ID conflicts with an earlier request."
                        .to_owned(),
                    diagnostic_cause: Some("request_id_conflict".to_owned()),
                };
                self.diagnostics.push(record);
                return Err(EngineError::RequestIdConflict);
            }
            return Ok(match &existing.status {
                RequestStatus::Pending => SubmitOutcome::Pending {
                    request_id: proposal.request_id,
                },
                RequestStatus::Scheduled(_) => SubmitOutcome::Scheduled {
                    request_id: proposal.request_id,
                },
                RequestStatus::Resolved(resolution) => SubmitOutcome::Resolved(resolution.clone()),
            });
        }
        if proposal.submitted_at_minute < self.now {
            return Err(EngineError::InputSubmittedInPast);
        }

        let sequence = self
            .scheduled
            .schedule(
                self.now,
                proposal.submitted_at_minute,
                EngineTask::Input(proposal.clone()),
            )
            .map_err(EngineError::Schedule)?;
        let _ = sequence;
        self.input_trace
            .push(InputTraceRecord::Submit(proposal.clone()));
        self.request_ledger.insert(
            proposal.request_id.clone(),
            RequestRecord {
                proposal: proposal.clone(),
                status: RequestStatus::Pending,
            },
        );

        if proposal.submitted_at_minute == self.now {
            self.advance_to_internal(self.now)?;
            let record = self
                .request_ledger
                .get(&proposal.request_id)
                .ok_or(EngineError::CorruptRequestLedger)?;
            if matches!(record.status, RequestStatus::Scheduled(_)) {
                return Ok(SubmitOutcome::Scheduled {
                    request_id: proposal.request_id,
                });
            }
            if let RequestStatus::Resolved(resolution) = &record.status {
                return Ok(SubmitOutcome::Resolved(resolution.clone()));
            }
        }
        Ok(SubmitOutcome::Pending {
            request_id: proposal.request_id,
        })
    }

    /// Advances the deterministic clock and processes all tasks due at or before `target`.
    pub fn advance_to(&mut self, target: SimMinute) -> Result<(), EngineError> {
        if target < self.now {
            return Err(EngineError::TimeCannotMoveBackward);
        }
        self.advance_to_internal(target)?;
        self.input_trace.push(InputTraceRecord::AdvanceTo(target));
        Ok(())
    }

    fn advance_to_internal(&mut self, target: SimMinute) -> Result<(), EngineError> {
        let mut journal = AdvanceJournal::new(self);
        while self.scheduled.peek_due_inclusive(target).is_some() {
            let Some(task) = self
                .scheduled
                .pop_due_inclusive_logged(target, &mut journal.scheduler)
            else {
                break;
            };
            self.now = task.due;
            let result = match task.payload {
                EngineTask::Input(proposal) => self.process_input(proposal, &mut journal),
                EngineTask::MessageDelivery { request_id } => {
                    self.deliver_message(request_id, &mut journal)
                }
                EngineTask::RepairCheckpoint {
                    structure_id,
                    generation,
                } => self.repair_checkpoint(structure_id, generation, &mut journal),
                EngineTask::TransitArrival {
                    request_id,
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                    start_event_id,
                    arrival_event_id,
                } => self.process_arrival(
                    TransitArrivalTask {
                        request_id,
                        actor_id,
                        route_id,
                        origin,
                        destination,
                        departure_minute,
                        arrival_minute,
                        start_event_id,
                        arrival_event_id,
                    },
                    &mut journal,
                ),
            };
            if let Err(error) = result {
                journal.rollback(self);
                return Err(error);
            }
        }
        self.now = target;
        Ok(())
    }

    fn process_input(
        &mut self,
        proposal: ProposedInteraction,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
        let resolution = self.resolve(proposal.clone(), journal)?;
        if let Some(record) = self.request_ledger.get_mut(&proposal.request_id) {
            journal.undo.push(EngineUndo::RequestStatus {
                request_id: proposal.request_id.clone(),
                previous: record.status.clone(),
            });
            record.status = if self.messages.contains_key(&proposal.request_id)
                || self.repairs.values().any(|work| {
                    work.request_id == proposal.request_id && work.status == RepairStatus::Scheduled
                }) {
                RequestStatus::Scheduled(resolution.clone())
            } else {
                RequestStatus::Resolved(resolution.clone())
            };
        } else {
            return Err(EngineError::CorruptRequestLedger);
        }
        self.interrupt_invalid_repairs(journal)?;
        self.interrupt_messages(journal)?;
        self.diagnostics.push(DiagnosticRecord {
            at_minute: self.now,
            request_id: proposal.request_id,
            disposition: Some(resolution.disposition),
            actor_feedback: resolution.actor_feedback.clone(),
            diagnostic_cause: resolution.diagnostic_cause.clone(),
        });
        Ok(())
    }

    fn rejected(&self, request_id: RequestId, cause: &str) -> OperationResolution {
        OperationResolution {
            request_id,
            disposition: Disposition::RejectedBeforeAttempt,
            event_ids: Vec::new(),
            actor_feedback: "The request could not be started under current conditions.".to_owned(),
            diagnostic_cause: Some(cause.to_owned()),
        }
    }

    fn unsupported(&self, request_id: RequestId, cause: &str) -> OperationResolution {
        OperationResolution {
            request_id,
            disposition: Disposition::UnsupportedByCurrentModel,
            event_ids: Vec::new(),
            actor_feedback: "The current model cannot resolve this proposed effect.".to_owned(),
            diagnostic_cause: Some(cause.to_owned()),
        }
    }
}
