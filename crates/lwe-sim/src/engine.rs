//! Sequential authoritative command resolution for the M1 world-core slice.

use std::collections::{BTreeMap, BTreeSet};

use crate::fixture::{Fixture, FixtureMetadata};
use crate::model::{
    ActorId, EntityId, Position, ProposedInteraction, RequestId, RouteId, StockLot, StockLotId,
    WorldState, WorldValidationError,
};
use crate::runtime::{
    RNG_ALGORITHM_ID, RestoreError, ScheduleError, Scheduler, SchedulerState, SimMinute, SplitMix64,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub enum InputTraceRecord {
    Submit(ProposedInteraction),
    AdvanceTo(SimMinute),
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct EventId(String);

impl EventId {
    fn for_request(request_id: &RequestId, phase: &str) -> Self {
        let id = request_id.as_str();
        Self(format!("EV{}:{}:{}", id.len(), id, phase))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorldEventKind {
    TravelStarted {
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        arrival_minute: SimMinute,
    },
    TravelArrived {
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
    },
    StockPossessionTransferred {
        stock_lot_id: StockLotId,
        transferred_lot_id: Option<StockLotId>,
        quantity: u64,
        target_actor_id: ActorId,
        legal_owner_id: EntityId,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorldEvent {
    pub id: EventId,
    pub at_minute: SimMinute,
    pub actor_id: ActorId,
    pub request_id: RequestId,
    pub kind: WorldEventKind,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Succeeded,
    RejectedBeforeAttempt,
    UnsupportedByCurrentModel,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OperationResolution {
    pub request_id: RequestId,
    pub disposition: Disposition,
    pub event_ids: Vec<EventId>,
    pub actor_feedback: String,
    pub diagnostic_cause: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", content = "result", rename_all = "snake_case")]
pub enum SubmitOutcome {
    Pending { request_id: RequestId },
    Resolved(OperationResolution),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticRecord {
    pub at_minute: SimMinute,
    pub request_id: RequestId,
    pub disposition: Option<Disposition>,
    pub actor_feedback: String,
    pub diagnostic_cause: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub(crate) enum EngineTask {
    Input(ProposedInteraction),
    TransitArrival {
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        departure_minute: SimMinute,
        arrival_minute: SimMinute,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RequestStatus {
    Pending,
    Resolved(OperationResolution),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RequestRecord {
    pub proposal: ProposedInteraction,
    pub status: RequestStatus,
}

/// Persistence DTO. Public loading goes through the persistence adapter, then `restore` validates it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EngineState {
    pub fixture: FixtureMetadata,
    pub world: WorldState,
    pub now: SimMinute,
    pub scheduled: SchedulerState<EngineTask>,
    pub rng_algorithm_id: String,
    pub rng_state_hex: String,
    pub rng_draw_count: u64,
    pub request_ledger: BTreeMap<RequestId, RequestRecord>,
    pub input_trace: Vec<InputTraceRecord>,
    pub events: Vec<WorldEvent>,
    pub diagnostics: Vec<DiagnosticRecord>,
    pub next_generated_lot_id: u64,
}

pub struct Engine {
    fixture: FixtureMetadata,
    world: WorldState,
    now: SimMinute,
    scheduled: Scheduler<EngineTask>,
    rng: SplitMix64,
    request_ledger: BTreeMap<RequestId, RequestRecord>,
    input_trace: Vec<InputTraceRecord>,
    events: Vec<WorldEvent>,
    diagnostics: Vec<DiagnosticRecord>,
    next_generated_lot_id: u64,
}

impl Engine {
    pub fn new(fixture: Fixture) -> Result<Self, EngineError> {
        let (world, metadata) = fixture.into_parts();
        world.validate().map_err(EngineError::InvalidWorld)?;
        world
            .validate_m1_stock_participants()
            .map_err(EngineError::InvalidWorld)?;
        let rng_seed = u64::from_str_radix(&metadata.simulation.rng_state_hex_at_t0, 16)
            .map_err(|_| EngineError::InvalidRngState)?;
        let rng_draw_count = metadata_rng_draw_count(&metadata);
        let start_minute = metadata.simulation.start_minute;
        Ok(Self {
            now: start_minute,
            fixture: metadata,
            world,
            scheduled: Scheduler::new(),
            rng: SplitMix64::from_state(rng_seed, rng_draw_count),
            request_ledger: BTreeMap::new(),
            input_trace: Vec::new(),
            events: Vec::new(),
            diagnostics: Vec::new(),
            next_generated_lot_id: 0,
        })
    }

    pub fn now(&self) -> SimMinute {
        self.now
    }

    pub fn world(&self) -> &WorldState {
        &self.world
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
        self.input_trace.push(InputTraceRecord::AdvanceTo(target));
        self.advance_to_internal(target)
    }

    fn advance_to_internal(&mut self, target: SimMinute) -> Result<(), EngineError> {
        while let Some(task) = self.scheduled.pop_due_inclusive(target) {
            self.now = task.due;
            match task.payload {
                EngineTask::Input(proposal) => self.process_input(proposal)?,
                EngineTask::TransitArrival {
                    request_id,
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                } => self.process_arrival(TransitArrivalTask {
                    request_id,
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                })?,
            }
        }
        self.now = target;
        Ok(())
    }

    fn process_input(&mut self, proposal: ProposedInteraction) -> Result<(), EngineError> {
        let resolution = self.resolve(proposal.clone());
        if let Some(record) = self.request_ledger.get_mut(&proposal.request_id) {
            record.status = RequestStatus::Resolved(resolution.clone());
        } else {
            return Err(EngineError::CorruptRequestLedger);
        }
        self.diagnostics.push(DiagnosticRecord {
            at_minute: self.now,
            request_id: proposal.request_id,
            disposition: Some(resolution.disposition),
            actor_feedback: resolution.actor_feedback.clone(),
            diagnostic_cause: resolution.diagnostic_cause.clone(),
        });
        Ok(())
    }

    fn resolve(&mut self, proposal: ProposedInteraction) -> OperationResolution {
        if proposal.desired_effects.len() != 1 {
            return self.unsupported(
                proposal.request_id,
                "no single supported effect was proposed",
            );
        }
        let effect = &proposal.desired_effects[0];
        match effect.kind.as_str() {
            "begin_travel" => {
                if proposal
                    .method_hint
                    .as_deref()
                    .is_some_and(|method| method != "begin_travel")
                {
                    return self
                        .unsupported(proposal.request_id, "method is not supported for travel");
                }
                let Ok(payload) = serde_json::from_value::<TravelPayload>(effect.payload.clone())
                else {
                    return self.rejected(proposal.request_id, "invalid_travel_payload");
                };
                self.begin_travel(proposal, payload)
            }
            "owner_authorized_possession_transfer" => {
                if proposal
                    .method_hint
                    .as_deref()
                    .is_some_and(|method| method != "owner_authorized_possession_transfer")
                {
                    return self.unsupported(
                        proposal.request_id,
                        "method is not supported for this transfer",
                    );
                }
                let Ok(payload) = serde_json::from_value::<TransferPayload>(effect.payload.clone())
                else {
                    return self.rejected(proposal.request_id, "invalid_transfer_payload");
                };
                self.transfer_possession(proposal, payload)
            }
            _ => self.unsupported(proposal.request_id, "no applicable M1 interaction model"),
        }
    }

    fn begin_travel(
        &mut self,
        proposal: ProposedInteraction,
        payload: TravelPayload,
    ) -> OperationResolution {
        let Some(actor) = self.world.actor(&proposal.actor_id) else {
            return self.rejected(proposal.request_id, "actor_not_found");
        };
        let origin = match &actor.position {
            Position::AtLocation(origin) => origin.clone(),
            Position::InTransit { .. } => {
                return self.rejected(proposal.request_id, "actor_not_at_a_location");
            }
        };
        let Some(route) = self.world.route(&payload.route_id) else {
            return self.rejected(proposal.request_id, "route_not_found");
        };
        let destination = if route.from == origin {
            route.to.clone()
        } else if route.bidirectional && route.to == origin {
            route.from.clone()
        } else {
            return self.rejected(proposal.request_id, "route_does_not_start_here");
        };
        if let Some(requirement) = &route.requirement {
            let Some((condition, _)) = self.world.structure_condition(&requirement.object_id)
            else {
                return self.rejected(proposal.request_id, "route_unavailable");
            };
            if condition < requirement.minimum_condition {
                return self.rejected(proposal.request_id, "route_unavailable");
            }
        }
        let Some(arrival_minute) = self.now.checked_add(route.duration_minutes.value()) else {
            return self.rejected(proposal.request_id, "travel_time_overflow");
        };
        let request_id = proposal.request_id.clone();
        let actor_id = proposal.actor_id.clone();
        let route_id = route.id.clone();
        let event = WorldEvent {
            id: EventId::for_request(&request_id, "travel_started"),
            at_minute: self.now,
            actor_id: actor_id.clone(),
            request_id: request_id.clone(),
            kind: WorldEventKind::TravelStarted {
                route_id: route_id.clone(),
                origin: origin.clone(),
                destination: destination.clone(),
                arrival_minute,
            },
        };
        let task = EngineTask::TransitArrival {
            request_id: request_id.clone(),
            actor_id: actor_id.clone(),
            route_id: route_id.clone(),
            origin: origin.clone(),
            destination: destination.clone(),
            departure_minute: self.now,
            arrival_minute,
        };
        let mut staged_scheduler = self.scheduled.clone();
        if staged_scheduler
            .schedule(self.now, arrival_minute, task)
            .is_err()
        {
            return self.rejected(proposal.request_id, "unable_to_schedule_arrival");
        }
        let Some(actor) = self.world.actors_mut_for_engine().get_mut(&actor_id) else {
            return self.rejected(request_id, "actor_not_found");
        };
        actor.position = Position::InTransit {
            route_id,
            origin: origin.clone(),
            destination,
            departure_minute: self.now,
            arrival_minute,
        };
        self.scheduled = staged_scheduler;
        self.events.push(event.clone());
        OperationResolution {
            request_id,
            disposition: Disposition::Succeeded,
            event_ids: vec![event.id],
            actor_feedback: "Travel began.".to_owned(),
            diagnostic_cause: None,
        }
    }

    fn transfer_possession(
        &mut self,
        proposal: ProposedInteraction,
        payload: TransferPayload,
    ) -> OperationResolution {
        if payload.quantity == 0 {
            return self.rejected(proposal.request_id, "transfer_quantity_must_be_positive");
        }
        let Some(source) = self.world.actor(&proposal.actor_id) else {
            return self.rejected(proposal.request_id, "actor_not_found");
        };
        let Position::AtLocation(source_location) = &source.position else {
            return self.rejected(proposal.request_id, "source_not_at_a_location");
        };
        let Some(target) = self.world.actor(&payload.target_actor_id) else {
            return self.rejected(proposal.request_id, "recipient_not_found");
        };
        let Position::AtLocation(target_location) = &target.position else {
            return self.rejected(proposal.request_id, "recipient_not_at_a_location");
        };
        if source_location != target_location || proposal.actor_id == payload.target_actor_id {
            return self.rejected(proposal.request_id, "recipient_not_co_located");
        }
        let Some(lot) = self.world.stock_lot(&payload.stock_lot_id) else {
            return self.rejected(proposal.request_id, "stock_lot_not_found");
        };
        let source_entity = proposal.actor_id.entity_id();
        if lot.holder_id != source_entity || lot.legal_owner_id != source_entity {
            return self.rejected(proposal.request_id, "source_cannot_authorize_transfer");
        }
        if payload.quantity > lot.quantity {
            return self.rejected(proposal.request_id, "insufficient_stock");
        }

        let old_owner = lot.legal_owner_id.clone();
        let source_lot_id = lot.id.clone();
        let is_partial = payload.quantity < lot.quantity;
        let (transferred_lot_id, next_allocator) = if is_partial {
            let Some((id, next)) = self.next_lot_id_candidate() else {
                return self.rejected(proposal.request_id, "stock_id_allocator_exhausted");
            };
            (Some(id), Some(next))
        } else {
            (None, None)
        };
        let event_id = EventId::for_request(&proposal.request_id, "stock_possession_transferred");
        let event = WorldEvent {
            id: event_id,
            at_minute: self.now,
            actor_id: proposal.actor_id.clone(),
            request_id: proposal.request_id.clone(),
            kind: WorldEventKind::StockPossessionTransferred {
                stock_lot_id: source_lot_id.clone(),
                transferred_lot_id: transferred_lot_id.clone(),
                quantity: payload.quantity,
                target_actor_id: payload.target_actor_id.clone(),
                legal_owner_id: old_owner.clone(),
            },
        };

        let mut staged_world = self.world.clone();
        if is_partial {
            let Some(source_lot) = staged_world
                .stock_lots_mut_for_engine()
                .get_mut(&source_lot_id)
            else {
                return self.rejected(proposal.request_id, "stock_lot_not_found");
            };
            let Some(remaining) = source_lot.quantity.checked_sub(payload.quantity) else {
                return self.rejected(proposal.request_id, "insufficient_stock");
            };
            source_lot.quantity = remaining;
            let Some(transferred_id) = transferred_lot_id.clone() else {
                return self.rejected(proposal.request_id, "stock_id_allocator_exhausted");
            };
            let resource = source_lot.resource.clone();
            let _ = source_lot;
            let new_lot = StockLot {
                id: transferred_id,
                resource,
                quantity: payload.quantity,
                holder_id: payload.target_actor_id.entity_id(),
                legal_owner_id: old_owner,
            };
            if let Err(error) = staged_world.insert_stock_lot(new_lot) {
                let cause = match error {
                    WorldValidationError::DuplicateStockLot(_) => "stock_id_collision",
                    WorldValidationError::MissingStockActor(_) => "stock_participant_missing",
                    _ => "stock_insert_validation_failed",
                };
                return self.rejected(proposal.request_id, cause);
            }
            if staged_world.validate().is_err() {
                return self.rejected(
                    proposal.request_id,
                    "stock_transfer_world_validation_failed",
                );
            }
            if staged_world.validate_m1_stock_participants().is_err() {
                return self.rejected(
                    proposal.request_id,
                    "stock_transfer_participant_validation_failed",
                );
            }
            let Some(next_allocator) = next_allocator else {
                return self.rejected(proposal.request_id, "stock_id_allocator_exhausted");
            };
            self.world = staged_world;
            self.next_generated_lot_id = next_allocator;
        } else if let Some(source_lot) = staged_world
            .stock_lots_mut_for_engine()
            .get_mut(&source_lot_id)
        {
            source_lot.holder_id = payload.target_actor_id.entity_id();
            if staged_world.validate().is_err()
                || staged_world.validate_m1_stock_participants().is_err()
            {
                return self.rejected(proposal.request_id, "stock_transfer_validation_failed");
            }
            self.world = staged_world;
        } else {
            return self.rejected(proposal.request_id, "stock_lot_not_found");
        }
        self.events.push(event.clone());
        OperationResolution {
            request_id: proposal.request_id,
            disposition: Disposition::Succeeded,
            event_ids: vec![event.id],
            actor_feedback: "Possession was transferred.".to_owned(),
            diagnostic_cause: None,
        }
    }

    fn next_lot_id_candidate(&self) -> Option<(StockLotId, u64)> {
        let mut candidate = self.next_generated_lot_id;
        loop {
            let next = candidate.checked_add(1)?;
            let id = StockLotId::new(format!("LOT_M1_{candidate:016X}"));
            if !self.world.entities().contains(&id.entity_id()) {
                return Some((id, next));
            }
            candidate = next;
        }
    }

    fn process_arrival(&mut self, task: TransitArrivalTask) -> Result<(), EngineError> {
        let expected = Position::InTransit {
            route_id: task.route_id.clone(),
            origin: task.origin.clone(),
            destination: task.destination.clone(),
            departure_minute: task.departure_minute,
            arrival_minute: task.arrival_minute,
        };
        let is_current = self
            .world
            .actor(&task.actor_id)
            .is_some_and(|actor| actor.position == expected)
            && self.now == task.arrival_minute;
        if !is_current {
            return Ok(());
        }
        let Some(actor) = self.world.actors_mut_for_engine().get_mut(&task.actor_id) else {
            return Ok(());
        };
        actor.position = Position::AtLocation(task.destination.clone());
        let event = WorldEvent {
            id: EventId::for_request(&task.request_id, "travel_arrived"),
            at_minute: self.now,
            actor_id: task.actor_id,
            request_id: task.request_id,
            kind: WorldEventKind::TravelArrived {
                route_id: task.route_id,
                origin: task.origin,
                destination: task.destination,
            },
        };
        self.events.push(event);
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

    pub(crate) fn snapshot_state(&self) -> EngineState {
        EngineState {
            fixture: self.fixture.clone(),
            world: self.world.clone(),
            now: self.now,
            scheduled: self.scheduled.to_state(),
            rng_algorithm_id: RNG_ALGORITHM_ID.to_owned(),
            rng_state_hex: format!("{:016X}", self.rng.state()),
            rng_draw_count: self.rng.draw_count(),
            request_ledger: self.request_ledger.clone(),
            input_trace: self.input_trace.clone(),
            events: self.events.clone(),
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
        validate_fixture_metadata(&state.fixture)?;
        let scheduled = Scheduler::from_state(state.now, state.scheduled)
            .map_err(EngineError::SchedulerRestore)?;
        validate_input_trace(
            &state.input_trace,
            state.fixture.simulation.start_minute,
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
        let rng_state = u64::from_str_radix(&state.rng_state_hex, 16)
            .map_err(|_| EngineError::InvalidRngState)?;
        Ok(Self {
            fixture: state.fixture,
            world: state.world,
            now: state.now,
            scheduled,
            rng: SplitMix64::from_state(rng_state, state.rng_draw_count),
            request_ledger: state.request_ledger,
            input_trace: state.input_trace,
            events: state.events,
            diagnostics: state.diagnostics,
            next_generated_lot_id: state.next_generated_lot_id,
        })
    }
}

fn metadata_rng_draw_count(metadata: &FixtureMetadata) -> u64 {
    metadata.simulation.rng_draws_at_t0
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct TravelPayload {
    route_id: RouteId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct TransferPayload {
    stock_lot_id: StockLotId,
    quantity: u64,
    target_actor_id: ActorId,
}

struct TransitArrivalTask {
    request_id: RequestId,
    actor_id: ActorId,
    route_id: RouteId,
    origin: crate::model::LocationId,
    destination: crate::model::LocationId,
    departure_minute: SimMinute,
    arrival_minute: SimMinute,
}

fn validate_fixture_metadata(metadata: &FixtureMetadata) -> Result<(), EngineError> {
    if metadata.schema_version != "lwe.old_crossing.fixture.v0"
        || metadata.fixture_version != "0.1.0"
        || metadata.simulation.rng_algorithm != RNG_ALGORITHM_ID
        || !metadata.initial_active_works.is_empty()
        || !metadata.initial_scheduled_external_commands.is_empty()
    {
        return Err(EngineError::InvalidFixtureMetadata);
    }
    Ok(())
}

fn validate_pending_requests(
    ledger: &BTreeMap<RequestId, RequestRecord>,
    scheduled: &Scheduler<EngineTask>,
) -> Result<(), EngineError> {
    let state = scheduled.to_state();
    let mut queued_inputs = BTreeMap::new();
    for task in state.tasks {
        if let EngineTask::Input(proposal) = task.payload {
            let count = queued_inputs
                .entry(proposal.request_id.clone())
                .or_insert(0_usize);
            *count += 1;
            let Some(record) = ledger.get(&proposal.request_id) else {
                return Err(EngineError::CorruptRequestLedger);
            };
            if record.proposal != proposal
                || record.status != RequestStatus::Pending
                || task.due != proposal.submitted_at_minute
            {
                return Err(EngineError::CorruptRequestLedger);
            }
        }
    }
    for (request_id, record) in ledger {
        let count = queued_inputs.get(request_id).copied().unwrap_or(0);
        match record.status {
            RequestStatus::Pending if count != 1 => return Err(EngineError::CorruptRequestLedger),
            RequestStatus::Resolved(_) if count != 0 => {
                return Err(EngineError::CorruptRequestLedger);
            }
            _ => {}
        }
        if &record.proposal.request_id != request_id {
            return Err(EngineError::CorruptRequestLedger);
        }
        if let RequestStatus::Resolved(resolution) = &record.status
            && &resolution.request_id != request_id
        {
            return Err(EngineError::CorruptRequestLedger);
        }
    }
    if queued_inputs.values().any(|count| *count != 1) {
        return Err(EngineError::CorruptRequestLedger);
    }
    Ok(())
}

fn validate_input_trace(
    input_trace: &[InputTraceRecord],
    start_minute: SimMinute,
    now: SimMinute,
    ledger: &BTreeMap<RequestId, RequestRecord>,
) -> Result<(), EngineError> {
    let mut cursor = start_minute;
    let mut first_submissions = BTreeMap::new();
    for record in input_trace {
        match record {
            InputTraceRecord::Submit(proposal) => {
                if proposal.request_id.as_str().trim().is_empty() {
                    return Err(EngineError::InvalidInputTrace);
                }
                if !first_submissions.contains_key(&proposal.request_id) {
                    if proposal.submitted_at_minute < cursor {
                        return Err(EngineError::InvalidInputTrace);
                    }
                    first_submissions.insert(proposal.request_id.clone(), proposal);
                }
            }
            InputTraceRecord::AdvanceTo(target) => {
                if target < &cursor {
                    return Err(EngineError::InvalidInputTrace);
                }
                cursor = *target;
            }
        }
    }
    if cursor != now {
        return Err(EngineError::InvalidInputTrace);
    }
    for (request_id, record) in ledger {
        if first_submissions.get(request_id).copied() != Some(&record.proposal) {
            return Err(EngineError::InvalidInputTrace);
        }
    }
    Ok(())
}

fn validate_transit_tasks(
    world: &WorldState,
    scheduled: &Scheduler<EngineTask>,
    ledger: &BTreeMap<RequestId, RequestRecord>,
    events: &[WorldEvent],
) -> Result<(), EngineError> {
    let mut arrivals: BTreeMap<ActorId, Vec<(SimMinute, EngineTask)>> = BTreeMap::new();
    for task in scheduled.to_state().tasks {
        if let EngineTask::TransitArrival {
            request_id,
            actor_id,
            route_id,
            origin,
            destination,
            departure_minute,
            arrival_minute,
            ..
        } = &task.payload
        {
            if task.due != *arrival_minute {
                return Err(EngineError::TransitTaskMismatch);
            }
            let Some(actor) = world.actor(actor_id) else {
                return Err(EngineError::TransitTaskMismatch);
            };
            let expected = Position::InTransit {
                route_id: route_id.clone(),
                origin: origin.clone(),
                destination: destination.clone(),
                departure_minute: *departure_minute,
                arrival_minute: *arrival_minute,
            };
            if actor.position != expected {
                return Err(EngineError::TransitTaskMismatch);
            }
            let started_event_exists = events.iter().any(|event| {
                event.request_id == *request_id
                    && matches!(
                        &event.kind,
                        WorldEventKind::TravelStarted {
                            route_id: event_route,
                            origin: event_origin,
                            destination: event_destination,
                            arrival_minute: event_arrival,
                        } if event_route == route_id
                            && event_origin == origin
                            && event_destination == destination
                            && event_arrival == arrival_minute
                    )
            });
            let request_succeeded = ledger.get(request_id).is_some_and(|record| {
                matches!(
                    &record.status,
                    RequestStatus::Resolved(resolution)
                        if resolution.disposition == Disposition::Succeeded
                )
            });
            if !started_event_exists || !request_succeeded {
                return Err(EngineError::TransitTaskMismatch);
            }
            arrivals
                .entry(actor_id.clone())
                .or_default()
                .push((task.due, task.payload.clone()));
        }
    }
    for actor in world.actors().values() {
        match &actor.position {
            Position::AtLocation(_) if arrivals.contains_key(&actor.id) => {
                return Err(EngineError::TransitTaskMismatch);
            }
            Position::AtLocation(_) => {}
            Position::InTransit { .. } => {
                if arrivals.get(&actor.id).map(Vec::len) != Some(1) {
                    return Err(EngineError::TransitTaskMismatch);
                }
            }
        }
    }
    Ok(())
}

fn validate_events(
    events: &[WorldEvent],
    ledger: &BTreeMap<RequestId, RequestRecord>,
    world: &WorldState,
    now: SimMinute,
) -> Result<(), EngineError> {
    let mut ids = BTreeSet::new();
    let mut previous_time = SimMinute::new(0);
    for event in events {
        if event.at_minute > now
            || event.at_minute < previous_time
            || !ids.insert(event.id.clone())
            || !world.actors().contains_key(&event.actor_id)
        {
            return Err(EngineError::InvalidEventLog);
        }
        previous_time = event.at_minute;
        let Some(record) = ledger.get(&event.request_id) else {
            return Err(EngineError::InvalidEventLog);
        };
        if record.proposal.actor_id != event.actor_id {
            return Err(EngineError::InvalidEventLog);
        }
        let expected_phase = match event.kind {
            WorldEventKind::TravelStarted { .. } => "travel_started",
            WorldEventKind::TravelArrived { .. } => "travel_arrived",
            WorldEventKind::StockPossessionTransferred { .. } => "stock_possession_transferred",
        };
        if event.id != EventId::for_request(&event.request_id, expected_phase) {
            return Err(EngineError::InvalidEventLog);
        }
        if !matches!(
            &record.status,
            RequestStatus::Resolved(resolution) if resolution.disposition == Disposition::Succeeded
        ) {
            return Err(EngineError::InvalidEventLog);
        }
        if let WorldEventKind::TravelArrived {
            route_id,
            origin,
            destination,
        } = &event.kind
        {
            let has_start = events.iter().any(|prior| {
                prior.request_id == event.request_id
                    && matches!(
                        &prior.kind,
                        WorldEventKind::TravelStarted {
                            route_id: started_route,
                            origin: started_origin,
                            destination: started_destination,
                            arrival_minute,
                        } if started_route == route_id
                            && started_origin == origin
                            && started_destination == destination
                            && *arrival_minute == event.at_minute
                    )
                    && prior.at_minute <= event.at_minute
            });
            if !has_start {
                return Err(EngineError::InvalidEventLog);
            }
        }
    }
    for event in events {
        if let WorldEventKind::TravelStarted {
            route_id,
            origin,
            destination,
            arrival_minute,
        } = &event.kind
            && arrival_minute <= &now
        {
            let has_arrival = events.iter().any(|arrival| {
                arrival.request_id == event.request_id
                    && arrival.at_minute == *arrival_minute
                    && matches!(
                        &arrival.kind,
                        WorldEventKind::TravelArrived {
                            route_id: arrived_route,
                            origin: arrived_origin,
                            destination: arrived_destination,
                        } if arrived_route == route_id
                            && arrived_origin == origin
                            && arrived_destination == destination
                    )
            });
            if !has_arrival {
                return Err(EngineError::InvalidEventLog);
            }
        }
    }
    for (request_id, record) in ledger {
        let RequestStatus::Resolved(resolution) = &record.status else {
            continue;
        };
        let expected_ids: Vec<_> = events
            .iter()
            .filter(|event| {
                event.request_id == *request_id
                    && !matches!(event.kind, WorldEventKind::TravelArrived { .. })
            })
            .map(|event| event.id.clone())
            .collect();
        if resolution.event_ids != expected_ids {
            return Err(EngineError::InvalidEventLog);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    InvalidWorld(WorldValidationError),
    InvalidRngState,
    InvalidFixtureMetadata,
    EmptyRequestId,
    InputSubmittedInPast,
    TimeCannotMoveBackward,
    RequestIdConflict,
    Schedule(ScheduleError),
    SchedulerRestore(RestoreError),
    CorruptRequestLedger,
    InvalidInputTrace,
    TransitTaskMismatch,
    InvalidEventLog,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidWorld(_) => formatter.write_str("world state is invalid"),
            Self::InvalidRngState => formatter.write_str("RNG state is invalid or incompatible"),
            Self::InvalidFixtureMetadata => formatter.write_str("fixture metadata is incompatible"),
            Self::EmptyRequestId => formatter.write_str("request ID must not be empty"),
            Self::InputSubmittedInPast => {
                formatter.write_str("input time precedes current simulation time")
            }
            Self::TimeCannotMoveBackward => {
                formatter.write_str("simulation time cannot move backward")
            }
            Self::RequestIdConflict => {
                formatter.write_str("request ID was reused with a different payload")
            }
            Self::Schedule(error) => write!(formatter, "cannot schedule task: {error}"),
            Self::SchedulerRestore(error) => write!(formatter, "cannot restore scheduler: {error}"),
            Self::CorruptRequestLedger => {
                formatter.write_str("request ledger does not match queued inputs")
            }
            Self::InvalidInputTrace => formatter
                .write_str("input trace is inconsistent with engine time or request ledger"),
            Self::TransitTaskMismatch => {
                formatter.write_str("transit position does not match an arrival task")
            }
            Self::InvalidEventLog => {
                formatter.write_str("event log is inconsistent with engine state")
            }
        }
    }
}

impl std::error::Error for EngineError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::load_old_crossing_v0;
    use crate::runtime::Scheduled;

    #[test]
    fn restoring_transit_requires_the_matching_request_and_departure_event() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new("RESTORE_TRAVEL"),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                SimMinute::new(0),
            ))
            .unwrap();
        let mut state = engine.snapshot_state();
        let Some(Scheduled {
            payload: EngineTask::TransitArrival { request_id, .. },
            ..
        }) = state.scheduled.tasks.first_mut()
        else {
            panic!("travel must schedule one arrival");
        };
        *request_id = RequestId::new("UNRELATED_REQUEST");

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::TransitTaskMismatch)
        ));
    }

    #[test]
    fn restoring_rejects_clock_advanced_without_a_recorded_control_input() {
        let engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        let mut state = engine.snapshot_state();
        state.now = SimMinute::new(1);

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::InvalidInputTrace)
        ));
    }

    #[test]
    fn restoring_rejects_completed_travel_without_its_arrival_event() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new("RESTORE_COMPLETED_TRAVEL"),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                SimMinute::new(0),
            ))
            .unwrap();
        engine.advance_to(SimMinute::new(120)).unwrap();
        let mut state = engine.snapshot_state();
        state
            .events
            .retain(|event| !matches!(event.kind, WorldEventKind::TravelArrived { .. }));

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::InvalidEventLog)
        ));
    }
}
