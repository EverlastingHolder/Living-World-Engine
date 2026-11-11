//! Sequential authoritative command resolution for the M1 world-core slice.

use std::collections::{BTreeMap, BTreeSet};

use crate::bootstrap::{AgentPrivateState, WorldBootstrap};
use crate::fixture::Fixture;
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct EventId(u64);

impl EventId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CausalOrigin {
    ActorAction,
    PhysicalProcess,
    Environment,
    Other,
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
        actor_id: ActorId,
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
    pub origin: CausalOrigin,
    pub actor_id: Option<ActorId>,
    pub request_id: Option<RequestId>,
    pub parent_event_ids: Vec<EventId>,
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
        arrival_event_id: EventId,
    },
}

/// Closed internal change set: only the currently modeled M1 rules can construct these values.
#[derive(Clone)]
enum ValidatedChange {
    BeginTravel {
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        departure_minute: SimMinute,
        arrival_minute: SimMinute,
    },
    TransferPossession {
        request_id: RequestId,
        actor_id: ActorId,
        stock_lot_id: StockLotId,
        quantity: u64,
        target_actor_id: ActorId,
        transferred_lot_id: Option<StockLotId>,
        next_lot_allocator: Option<u64>,
    },
    ArriveTravel {
        actor_id: ActorId,
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        departure_minute: SimMinute,
        arrival_minute: SimMinute,
        event_id: EventId,
        parent_event_id: EventId,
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

#[derive(Clone)]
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
    next_event_sequence: u64,
    diagnostics: Vec<DiagnosticRecord>,
    next_generated_lot_id: u64,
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
        world.validate().map_err(EngineError::InvalidWorld)?;
        world
            .validate_m1_stock_participants()
            .map_err(EngineError::InvalidWorld)?;
        validate_bootstrap(&bootstrap)?;
        let rng_seed = u64::from_str_radix(&bootstrap.config.rng_state_hex, 16)
            .map_err(|_| EngineError::InvalidRngState)?;
        let rng_draw_count = bootstrap.config.rng_draw_count;
        let start_minute = bootstrap.config.start_minute;
        let agent_private_state = bootstrap.metadata.initial_agent_private_state.clone();
        validate_agent_private_state(&agent_private_state, &world)?;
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
            next_event_sequence: 0,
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
        self.advance_to_internal(target)?;
        self.input_trace.push(InputTraceRecord::AdvanceTo(target));
        Ok(())
    }

    fn advance_to_internal(&mut self, target: SimMinute) -> Result<(), EngineError> {
        let mut staged = self.clone();
        while staged.scheduled.peek_due_inclusive(target).is_some() {
            let Some(task) = staged.scheduled.pop_due_inclusive(target) else {
                break;
            };
            staged.now = task.due;
            match task.payload {
                EngineTask::Input(proposal) => staged.process_input(proposal)?,
                EngineTask::TransitArrival {
                    request_id,
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                    arrival_event_id,
                } => staged.process_arrival(TransitArrivalTask {
                    request_id,
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                    arrival_event_id,
                })?,
            }
        }
        staged.now = target;
        *self = staged;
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
        match self.commit_validated_change(ValidatedChange::BeginTravel {
            request_id: request_id.clone(),
            actor_id: proposal.actor_id,
            route_id: route.id.clone(),
            origin,
            destination,
            departure_minute: self.now,
            arrival_minute,
        }) {
            Ok(events) => OperationResolution {
                request_id,
                disposition: Disposition::Succeeded,
                event_ids: events.into_iter().map(|event| event.id).collect(),
                actor_feedback: "Travel began.".to_owned(),
                diagnostic_cause: None,
            },
            Err(cause) => self.rejected(request_id, cause),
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
        let request_id = proposal.request_id.clone();
        match self.commit_validated_change(ValidatedChange::TransferPossession {
            request_id: request_id.clone(),
            actor_id: proposal.actor_id,
            stock_lot_id: source_lot_id,
            quantity: payload.quantity,
            target_actor_id: payload.target_actor_id,
            transferred_lot_id,
            next_lot_allocator: next_allocator,
        }) {
            Ok(events) => OperationResolution {
                request_id,
                disposition: Disposition::Succeeded,
                event_ids: events.into_iter().map(|event| event.id).collect(),
                actor_feedback: "Possession was transferred.".to_owned(),
                diagnostic_cause: None,
            },
            Err(cause) => self.rejected(request_id, cause),
        }
    }

    /// Revalidates and atomically applies one closed internal M1 change.
    fn commit_validated_change(
        &mut self,
        change: ValidatedChange,
    ) -> Result<Vec<WorldEvent>, &'static str> {
        let mut staged_world = self.world.clone();
        let mut staged_scheduler = self.scheduled.clone();
        let mut staged_lot_allocator = self.next_generated_lot_id;
        let mut staged_event_sequence = self.next_event_sequence;
        let mut committed_events = Vec::new();

        match change {
            ValidatedChange::BeginTravel {
                request_id,
                actor_id,
                route_id,
                origin,
                destination,
                departure_minute,
                arrival_minute,
            } => {
                if self.now != departure_minute {
                    return Err("travel_departure_time_changed");
                }
                let Some(actor) = staged_world.actor(&actor_id) else {
                    return Err("actor_not_found");
                };
                if actor.position != Position::AtLocation(origin.clone()) {
                    return Err("actor_position_changed");
                }
                let Some(route) = staged_world.route(&route_id) else {
                    return Err("route_not_found");
                };
                let allowed = (route.from == origin && route.to == destination)
                    || (route.bidirectional && route.to == origin && route.from == destination);
                if !allowed {
                    return Err("route_direction_changed");
                }
                if let Some(requirement) = &route.requirement {
                    let Some((condition, _)) =
                        staged_world.structure_condition(&requirement.object_id)
                    else {
                        return Err("route_unavailable");
                    };
                    if condition < requirement.minimum_condition {
                        return Err("route_unavailable");
                    }
                }
                if departure_minute.checked_add(route.duration_minutes.value())
                    != Some(arrival_minute)
                {
                    return Err("travel_arrival_time_changed");
                }
                let Some(sequence_after_reservation) = staged_event_sequence.checked_add(2) else {
                    return Err("event_id_sequence_exhausted");
                };
                let start_event_id = EventId::new(staged_event_sequence);
                let arrival_event_id = EventId::new(staged_event_sequence + 1);
                let task = EngineTask::TransitArrival {
                    request_id: request_id.clone(),
                    actor_id: actor_id.clone(),
                    route_id: route_id.clone(),
                    origin: origin.clone(),
                    destination: destination.clone(),
                    departure_minute,
                    arrival_minute,
                    arrival_event_id,
                };
                staged_scheduler
                    .schedule(self.now, arrival_minute, task)
                    .map_err(|_| "unable_to_schedule_arrival")?;
                let Some(actor) = staged_world.actors_mut_for_engine().get_mut(&actor_id) else {
                    return Err("actor_not_found");
                };
                actor.position = Position::InTransit {
                    route_id: route_id.clone(),
                    origin: origin.clone(),
                    destination: destination.clone(),
                    departure_minute,
                    arrival_minute,
                };
                staged_event_sequence = sequence_after_reservation;
                committed_events.push(WorldEvent {
                    id: start_event_id,
                    at_minute: self.now,
                    origin: CausalOrigin::ActorAction,
                    actor_id: Some(actor_id),
                    request_id: Some(request_id),
                    parent_event_ids: Vec::new(),
                    kind: WorldEventKind::TravelStarted {
                        route_id,
                        origin,
                        destination,
                        arrival_minute,
                    },
                });
            }
            ValidatedChange::TransferPossession {
                request_id,
                actor_id,
                stock_lot_id,
                quantity,
                target_actor_id,
                transferred_lot_id,
                next_lot_allocator,
            } => {
                if quantity == 0 {
                    return Err("transfer_quantity_must_be_positive");
                }
                let Some(source) = staged_world.actor(&actor_id) else {
                    return Err("actor_not_found");
                };
                let Position::AtLocation(source_location) = &source.position else {
                    return Err("source_not_at_a_location");
                };
                let Some(target) = staged_world.actor(&target_actor_id) else {
                    return Err("recipient_not_found");
                };
                if target.id == actor_id
                    || !matches!(&target.position, Position::AtLocation(location) if location == source_location)
                {
                    return Err("recipient_not_co_located");
                }
                let Some(lot) = staged_world.stock_lot(&stock_lot_id) else {
                    return Err("stock_lot_not_found");
                };
                let owner = lot.legal_owner_id.clone();
                if lot.holder_id != actor_id.entity_id() || owner != actor_id.entity_id() {
                    return Err("source_cannot_authorize_transfer");
                }
                if quantity > lot.quantity {
                    return Err("insufficient_stock");
                }
                let is_partial = quantity < lot.quantity;
                let (expected_id, expected_allocator) = if is_partial {
                    let Some((id, next)) = self.next_lot_id_candidate() else {
                        return Err("stock_id_allocator_exhausted");
                    };
                    (Some(id), Some(next))
                } else {
                    (None, None)
                };
                if transferred_lot_id != expected_id || next_lot_allocator != expected_allocator {
                    return Err("stock_allocator_state_changed");
                }
                let Some(sequence_after_reservation) = staged_event_sequence.checked_add(1) else {
                    return Err("event_id_sequence_exhausted");
                };
                let event_id = EventId::new(staged_event_sequence);
                if is_partial {
                    let Some(source_lot) = staged_world
                        .stock_lots_mut_for_engine()
                        .get_mut(&stock_lot_id)
                    else {
                        return Err("stock_lot_not_found");
                    };
                    let Some(remaining) = source_lot.quantity.checked_sub(quantity) else {
                        return Err("insufficient_stock");
                    };
                    source_lot.quantity = remaining;
                    let new_lot = StockLot {
                        id: expected_id.clone().ok_or("stock_id_allocator_exhausted")?,
                        resource: source_lot.resource.clone(),
                        quantity,
                        holder_id: target_actor_id.entity_id(),
                        legal_owner_id: owner.clone(),
                    };
                    staged_world
                        .insert_stock_lot(new_lot)
                        .map_err(|_| "stock_insert_validation_failed")?;
                    staged_lot_allocator =
                        expected_allocator.ok_or("stock_id_allocator_exhausted")?;
                } else {
                    let Some(source_lot) = staged_world
                        .stock_lots_mut_for_engine()
                        .get_mut(&stock_lot_id)
                    else {
                        return Err("stock_lot_not_found");
                    };
                    source_lot.holder_id = target_actor_id.entity_id();
                }
                staged_event_sequence = sequence_after_reservation;
                committed_events.push(WorldEvent {
                    id: event_id,
                    at_minute: self.now,
                    origin: CausalOrigin::ActorAction,
                    actor_id: Some(actor_id),
                    request_id: Some(request_id),
                    parent_event_ids: Vec::new(),
                    kind: WorldEventKind::StockPossessionTransferred {
                        stock_lot_id,
                        transferred_lot_id: expected_id,
                        quantity,
                        target_actor_id,
                        legal_owner_id: owner,
                    },
                });
            }
            ValidatedChange::ArriveTravel {
                actor_id,
                route_id,
                origin,
                destination,
                departure_minute,
                arrival_minute,
                event_id,
                parent_event_id,
            } => {
                if self.now != arrival_minute
                    || event_id.value() >= self.next_event_sequence
                    || !self.events.iter().any(|event| event.id == parent_event_id)
                {
                    return Err("travel_arrival_cause_or_time_invalid");
                }
                let expected = Position::InTransit {
                    route_id: route_id.clone(),
                    origin: origin.clone(),
                    destination: destination.clone(),
                    departure_minute,
                    arrival_minute,
                };
                let Some(actor) = staged_world.actors_mut_for_engine().get_mut(&actor_id) else {
                    return Err("actor_not_found");
                };
                if actor.position != expected {
                    return Err("stale_travel_arrival");
                }
                actor.position = Position::AtLocation(destination.clone());
                committed_events.push(WorldEvent {
                    id: event_id,
                    at_minute: self.now,
                    origin: CausalOrigin::PhysicalProcess,
                    actor_id: None,
                    request_id: None,
                    parent_event_ids: vec![parent_event_id],
                    kind: WorldEventKind::TravelArrived {
                        actor_id,
                        route_id,
                        origin,
                        destination,
                    },
                });
            }
        }

        staged_world
            .validate()
            .map_err(|_| "committed_world_validation_failed")?;
        staged_world
            .validate_m1_stock_participants()
            .map_err(|_| "committed_participant_validation_failed")?;
        self.world = staged_world;
        self.scheduled = staged_scheduler;
        self.next_generated_lot_id = staged_lot_allocator;
        self.next_event_sequence = staged_event_sequence;
        self.events.extend(committed_events.iter().cloned());
        Ok(committed_events)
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
        let Some(parent_event_id) = self.events.iter().find_map(|event| {
            (event.request_id.as_ref() == Some(&task.request_id)
                && matches!(
                    &event.kind,
                    WorldEventKind::TravelStarted {
                        route_id,
                        origin,
                        destination,
                        arrival_minute,
                    } if route_id == &task.route_id
                        && origin == &task.origin
                        && destination == &task.destination
                        && arrival_minute == &task.arrival_minute
                ))
            .then_some(event.id)
        }) else {
            return Err(EngineError::InvalidEventLog);
        };
        self.commit_validated_change(ValidatedChange::ArriveTravel {
            actor_id: task.actor_id,
            route_id: task.route_id,
            origin: task.origin,
            destination: task.destination,
            departure_minute: task.departure_minute,
            arrival_minute: task.arrival_minute,
            event_id: task.arrival_event_id,
            parent_event_id,
        })
        .map_err(|_| EngineError::InvalidEventLog)?;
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
        let rng_state = u64::from_str_radix(&state.rng_state_hex, 16)
            .map_err(|_| EngineError::InvalidRngState)?;
        Ok(Self {
            bootstrap: state.bootstrap,
            agent_private_state: state.agent_private_state,
            world: state.world,
            now: state.now,
            scheduled,
            rng: SplitMix64::from_state(rng_state, state.rng_draw_count),
            request_ledger: state.request_ledger,
            input_trace: state.input_trace,
            events: state.events,
            next_event_sequence: state.next_event_sequence,
            diagnostics: state.diagnostics,
            next_generated_lot_id: state.next_generated_lot_id,
        })
    }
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
    arrival_event_id: EventId,
}

fn validate_bootstrap(bootstrap: &WorldBootstrap) -> Result<(), EngineError> {
    if bootstrap.config.baseline_law_mode.trim().is_empty()
        || bootstrap.config.rng_algorithm_id != RNG_ALGORITHM_ID
        || bootstrap.config.rng_state_hex.len() != 16
        || !bootstrap
            .config
            .rng_state_hex
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(EngineError::InvalidBootstrap);
    }
    u64::from_str_radix(&bootstrap.config.rng_state_hex, 16)
        .map_err(|_| EngineError::InvalidBootstrap)?;
    bootstrap
        .world
        .validate()
        .map_err(EngineError::InvalidWorld)?;
    bootstrap
        .world
        .validate_m1_stock_participants()
        .map_err(EngineError::InvalidWorld)?;
    validate_agent_private_state(
        &bootstrap.metadata.initial_agent_private_state,
        &bootstrap.world,
    )?;
    Ok(())
}

fn validate_agent_private_state(
    state: &AgentPrivateState,
    world: &WorldState,
) -> Result<(), EngineError> {
    if state
        .agents
        .keys()
        .any(|actor_id| world.actor(actor_id).is_none())
    {
        return Err(EngineError::InvalidPrivateState);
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
            arrival_event_id,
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
                event.request_id.as_ref() == Some(request_id)
                    && event.id != *arrival_event_id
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
                ) && record.proposal.actor_id == *actor_id
            });
            let parent_matches_actor = events.iter().any(|event| {
                event.request_id.as_ref() == Some(request_id)
                    && event.actor_id.as_ref() == Some(actor_id)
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
            if !started_event_exists || !request_succeeded || !parent_matches_actor {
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
    let mut seen = BTreeSet::new();
    let mut previous_time = SimMinute::new(0);
    for event in events {
        if event.at_minute > now || event.at_minute < previous_time || !ids.insert(event.id) {
            return Err(EngineError::InvalidEventLog);
        }
        previous_time = event.at_minute;
        if event
            .parent_event_ids
            .iter()
            .any(|parent| !seen.contains(parent))
        {
            return Err(EngineError::InvalidEventLog);
        }
        if let Some(actor_id) = &event.actor_id
            && world.actor(actor_id).is_none()
        {
            return Err(EngineError::InvalidEventLog);
        }
        if let Some(request_id) = &event.request_id {
            let Some(record) = ledger.get(request_id) else {
                return Err(EngineError::InvalidEventLog);
            };
            if event
                .actor_id
                .as_ref()
                .is_some_and(|actor_id| &record.proposal.actor_id != actor_id)
                || !matches!(
                    &record.status,
                    RequestStatus::Resolved(resolution)
                        if resolution.disposition == Disposition::Succeeded
                )
            {
                return Err(EngineError::InvalidEventLog);
            }
        }
        validate_current_event_producer(event, events, ledger, world)?;
        seen.insert(event.id);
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
                arrival.parent_event_ids.contains(&event.id)
                    && arrival.at_minute == *arrival_minute
                    && matches!(
                        &arrival.kind,
                        WorldEventKind::TravelArrived {
                            route_id: arrived_route,
                            origin: arrived_origin,
                            destination: arrived_destination,
                            ..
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
            .filter(|event| event.request_id.as_ref() == Some(request_id))
            .map(|event| event.id)
            .collect();
        if resolution.event_ids != expected_ids {
            return Err(EngineError::InvalidEventLog);
        }
    }
    Ok(())
}

/// Checks this release's event producers separately from generic causal structure.
/// The origin enum can represent future causes, but M1 has no producer for them.
fn validate_current_event_producer(
    event: &WorldEvent,
    events: &[WorldEvent],
    ledger: &BTreeMap<RequestId, RequestRecord>,
    world: &WorldState,
) -> Result<(), EngineError> {
    match event.origin {
        CausalOrigin::ActorAction => {
            let (Some(actor_id), Some(request_id)) = (&event.actor_id, &event.request_id) else {
                return Err(EngineError::InvalidEventLog);
            };
            let Some(record) = ledger.get(request_id) else {
                return Err(EngineError::InvalidEventLog);
            };
            if record.proposal.actor_id != *actor_id
                || event.at_minute != record.proposal.submitted_at_minute
                || record.proposal.desired_effects.len() != 1
            {
                return Err(EngineError::InvalidEventLog);
            }
            let effect = &record.proposal.desired_effects[0];
            match (&event.kind, effect.kind.as_str()) {
                (
                    WorldEventKind::TravelStarted {
                        route_id,
                        origin,
                        destination,
                        arrival_minute,
                    },
                    "begin_travel",
                ) => {
                    if record
                        .proposal
                        .method_hint
                        .as_deref()
                        .is_some_and(|method| method != "begin_travel")
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                    let Ok(payload) =
                        serde_json::from_value::<TravelPayload>(effect.payload.clone())
                    else {
                        return Err(EngineError::InvalidEventLog);
                    };
                    let Some(route) = world.route(route_id) else {
                        return Err(EngineError::InvalidEventLog);
                    };
                    if payload.route_id != *route_id
                        || !route.allows_direction(origin, destination)
                        || event.at_minute.checked_add(route.duration_minutes.value())
                            != Some(*arrival_minute)
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                    if let Some(requirement) = &route.requirement {
                        let Some((condition, _)) =
                            world.structure_condition(&requirement.object_id)
                        else {
                            return Err(EngineError::InvalidEventLog);
                        };
                        if condition < requirement.minimum_condition {
                            return Err(EngineError::InvalidEventLog);
                        }
                    }
                }
                (
                    WorldEventKind::StockPossessionTransferred {
                        stock_lot_id,
                        transferred_lot_id,
                        quantity,
                        target_actor_id,
                        legal_owner_id,
                    },
                    "owner_authorized_possession_transfer",
                ) => {
                    if record
                        .proposal
                        .method_hint
                        .as_deref()
                        .is_some_and(|method| method != "owner_authorized_possession_transfer")
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                    let Ok(payload) =
                        serde_json::from_value::<TransferPayload>(effect.payload.clone())
                    else {
                        return Err(EngineError::InvalidEventLog);
                    };
                    if payload.stock_lot_id != *stock_lot_id
                        || payload.quantity != *quantity
                        || payload.target_actor_id != *target_actor_id
                        || *legal_owner_id != actor_id.entity_id()
                        || *quantity == 0
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                    let Some(source_lot) = world.stock_lot(stock_lot_id) else {
                        return Err(EngineError::InvalidEventLog);
                    };
                    if let Some(transferred_lot_id) = transferred_lot_id {
                        let Some(transferred_lot) = world.stock_lot(transferred_lot_id) else {
                            return Err(EngineError::InvalidEventLog);
                        };
                        if transferred_lot_id == stock_lot_id
                            || source_lot.legal_owner_id != actor_id.entity_id()
                            || transferred_lot.holder_id != target_actor_id.entity_id()
                            || transferred_lot.legal_owner_id != actor_id.entity_id()
                            || transferred_lot.quantity != *quantity
                            || transferred_lot.resource != source_lot.resource
                        {
                            return Err(EngineError::InvalidEventLog);
                        }
                    } else if source_lot.holder_id != target_actor_id.entity_id()
                        || source_lot.legal_owner_id != actor_id.entity_id()
                        || source_lot.quantity != *quantity
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                }
                _ => return Err(EngineError::InvalidEventLog),
            }
        }
        CausalOrigin::PhysicalProcess => {
            let [parent_id] = event.parent_event_ids.as_slice() else {
                return Err(EngineError::InvalidEventLog);
            };
            if event.actor_id.is_some() || event.request_id.is_some() {
                return Err(EngineError::InvalidEventLog);
            }
            let WorldEventKind::TravelArrived {
                actor_id,
                route_id,
                origin,
                destination,
            } = &event.kind
            else {
                return Err(EngineError::UnsupportedEventProducer);
            };
            let Some(parent) = events.iter().find(|prior| prior.id == *parent_id) else {
                return Err(EngineError::InvalidEventLog);
            };
            let WorldEventKind::TravelStarted {
                route_id: parent_route,
                origin: parent_origin,
                destination: parent_destination,
                arrival_minute,
            } = &parent.kind
            else {
                return Err(EngineError::InvalidEventLog);
            };
            let Some(parent_request_id) = parent.request_id.as_ref() else {
                return Err(EngineError::InvalidEventLog);
            };
            let Some(parent_request) = ledger.get(parent_request_id) else {
                return Err(EngineError::InvalidEventLog);
            };
            if parent.origin != CausalOrigin::ActorAction
                || parent.actor_id.as_ref() != Some(actor_id)
                || parent_route != route_id
                || parent_origin != origin
                || parent_destination != destination
                || *arrival_minute != event.at_minute
                || parent_request.proposal.actor_id != *actor_id
                || world.actor(actor_id).is_none()
            {
                return Err(EngineError::InvalidEventLog);
            }
        }
        CausalOrigin::Environment | CausalOrigin::Other => {
            return Err(EngineError::UnsupportedEventProducer);
        }
    }
    Ok(())
}

fn validate_event_allocator(
    next_event_sequence: u64,
    events: &[WorldEvent],
    scheduled: &Scheduler<EngineTask>,
) -> Result<(), EngineError> {
    let mut ids = BTreeSet::new();
    let mut maximum = None;
    for event in events {
        if !ids.insert(event.id) {
            return Err(EngineError::InvalidEventLog);
        }
        maximum = Some(maximum.map_or(event.id.value(), |value: u64| value.max(event.id.value())));
    }
    for task in scheduled.to_state().tasks {
        if let EngineTask::TransitArrival {
            arrival_event_id, ..
        } = task.payload
        {
            if !ids.insert(arrival_event_id) {
                return Err(EngineError::InvalidEventLog);
            }
            maximum = Some(maximum.map_or(arrival_event_id.value(), |value: u64| {
                value.max(arrival_event_id.value())
            }));
        }
    }
    if maximum.is_some_and(|maximum| maximum >= next_event_sequence) {
        return Err(EngineError::InvalidEventLog);
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    InvalidWorld(WorldValidationError),
    InvalidRngState,
    InvalidBootstrap,
    InvalidPrivateState,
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
    UnsupportedEventProducer,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidWorld(_) => formatter.write_str("world state is invalid"),
            Self::InvalidRngState => formatter.write_str("RNG state is invalid or incompatible"),
            Self::InvalidBootstrap => {
                formatter.write_str("world bootstrap is invalid or incompatible")
            }
            Self::InvalidPrivateState => {
                formatter.write_str("agent-private state references an unknown actor")
            }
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
            Self::UnsupportedEventProducer => {
                formatter.write_str("event cause and kind are unsupported by the current M1 rules")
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

    #[test]
    fn events_use_monotonic_ids_and_arrival_is_a_child_physical_process() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new("CAUSE_TRAVEL"),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                SimMinute::new(0),
            ))
            .unwrap();
        let start = engine.events()[0].clone();
        engine.advance_to(SimMinute::new(120)).unwrap();

        let arrival = &engine.events()[1];
        assert_eq!(start.id, EventId::new(0));
        assert_eq!(arrival.id, EventId::new(1));
        assert_eq!(start.origin, CausalOrigin::ActorAction);
        assert_eq!(start.actor_id, Some(ActorId::new("N1")));
        assert_eq!(start.request_id, Some(RequestId::new("CAUSE_TRAVEL")));
        assert_eq!(arrival.origin, CausalOrigin::PhysicalProcess);
        assert_eq!(arrival.actor_id, None);
        assert_eq!(arrival.request_id, None);
        assert_eq!(arrival.parent_event_ids, vec![start.id]);
        assert!(
            matches!(&arrival.kind, WorldEventKind::TravelArrived { actor_id, .. } if actor_id == &ActorId::new("N1"))
        );
    }

    #[test]
    fn repeated_same_kind_events_have_distinct_allocator_ids() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        for index in 0..3 {
            engine
                .submit(ProposedInteraction::transfer_possession(
                    RequestId::new(format!("SAME_KIND_{index}")),
                    ActorId::new("N1"),
                    StockLotId::new("LOT_N1_COIN"),
                    1,
                    ActorId::new("N2"),
                    SimMinute::new(0),
                ))
                .unwrap();
        }

        assert_eq!(
            engine
                .events()
                .iter()
                .map(|event| event.id.value())
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(engine.events().iter().all(|event| {
            event.origin == CausalOrigin::ActorAction
                && matches!(
                    event.kind,
                    WorldEventKind::StockPossessionTransferred { .. }
                )
        }));
        assert!(Engine::restore(engine.snapshot_state()).is_ok());
    }

    #[test]
    fn event_id_exhaustion_rejects_without_partially_starting_travel() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine.next_event_sequence = u64::MAX;
        let before = engine.world().clone();

        let outcome = engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new("EVENT_ID_OVERFLOW"),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                SimMinute::new(0),
            ))
            .unwrap();

        assert!(matches!(
            outcome,
            SubmitOutcome::Resolved(OperationResolution {
                disposition: Disposition::RejectedBeforeAttempt,
                ..
            })
        ));
        assert_eq!(engine.world(), &before);
        assert!(engine.events().is_empty());
        assert!(engine.scheduled.to_state().tasks.is_empty());
        assert_eq!(engine.next_event_sequence, u64::MAX);
    }

    #[test]
    fn restore_rejects_dangling_or_nonpreceding_event_parents() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new("PARENT_TRAVEL"),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                SimMinute::new(0),
            ))
            .unwrap();
        engine.advance_to(SimMinute::new(120)).unwrap();
        let mut state = engine.snapshot_state();
        state.events[1].parent_event_ids = vec![EventId::new(99)];

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::InvalidEventLog)
        ));

        let mut state = engine.snapshot_state();
        state.events[0].parent_event_ids = vec![state.events[1].id];
        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::InvalidEventLog)
        ));
    }

    #[test]
    fn restore_rejects_duplicate_ids_and_allocator_behind_emitted_ids() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::transfer_possession(
                RequestId::new("DUPLICATE_EVENT_A"),
                ActorId::new("N1"),
                StockLotId::new("LOT_N1_WOOD"),
                1,
                ActorId::new("N2"),
                SimMinute::new(0),
            ))
            .unwrap();
        engine
            .submit(ProposedInteraction::transfer_possession(
                RequestId::new("DUPLICATE_EVENT_B"),
                ActorId::new("N1"),
                StockLotId::new("LOT_N1_COIN"),
                1,
                ActorId::new("N2"),
                SimMinute::new(0),
            ))
            .unwrap();

        let mut duplicate = engine.snapshot_state();
        duplicate.events[1].id = duplicate.events[0].id;
        assert!(matches!(
            Engine::restore(duplicate),
            Err(EngineError::InvalidEventLog)
        ));

        let mut reused = engine.snapshot_state();
        reused.next_event_sequence = 1;
        assert!(matches!(
            Engine::restore(reused),
            Err(EngineError::InvalidEventLog)
        ));
    }

    #[test]
    fn all_causal_origin_values_round_trip_without_producer_side_effects() {
        for origin in [
            CausalOrigin::ActorAction,
            CausalOrigin::PhysicalProcess,
            CausalOrigin::Environment,
            CausalOrigin::Other,
        ] {
            let encoded = serde_json::to_string(&origin).unwrap();
            let decoded: CausalOrigin = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, origin);
        }
    }

    #[test]
    fn failed_typed_change_staging_leaves_engine_state_unchanged() {
        let engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        let cases = vec![
            (
                engine.clone(),
                ValidatedChange::BeginTravel {
                    request_id: RequestId::new("ROLLBACK_START"),
                    actor_id: ActorId::new("N1"),
                    route_id: RouteId::new("MISSING_ROUTE"),
                    origin: crate::model::LocationId::new("OLD_CROSSING_A"),
                    destination: crate::model::LocationId::new("OLD_CROSSING_F"),
                    departure_minute: SimMinute::new(0),
                    arrival_minute: SimMinute::new(120),
                },
            ),
            (
                engine.clone(),
                ValidatedChange::TransferPossession {
                    request_id: RequestId::new("ROLLBACK_TRANSFER"),
                    actor_id: ActorId::new("N1"),
                    stock_lot_id: StockLotId::new("LOT_N1_WOOD"),
                    quantity: u64::MAX,
                    target_actor_id: ActorId::new("N2"),
                    transferred_lot_id: None,
                    next_lot_allocator: None,
                },
            ),
            (
                engine.clone(),
                ValidatedChange::ArriveTravel {
                    actor_id: ActorId::new("N1"),
                    route_id: RouteId::new("ROUTE_AF"),
                    origin: crate::model::LocationId::new("OLD_CROSSING_A"),
                    destination: crate::model::LocationId::new("OLD_CROSSING_F"),
                    departure_minute: SimMinute::new(0),
                    arrival_minute: SimMinute::new(120),
                    event_id: EventId::new(0),
                    parent_event_id: EventId::new(99),
                },
            ),
        ];

        for (mut candidate, change) in cases {
            let before = candidate.snapshot_state();
            assert!(candidate.commit_validated_change(change).is_err());
            assert_eq!(candidate.snapshot_state(), before);
        }
    }

    #[test]
    fn preallocated_arrival_ids_may_appear_later_in_factual_log_order() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        for (request_id, actor_id) in [("N1_TO_F", "N1"), ("N2_TO_A", "N2")] {
            engine
                .submit(ProposedInteraction::begin_travel(
                    RequestId::new(request_id),
                    ActorId::new(actor_id),
                    RouteId::new("ROUTE_AF"),
                    SimMinute::new(0),
                ))
                .unwrap();
        }
        engine.advance_to(SimMinute::new(120)).unwrap();

        let ids: Vec<_> = engine
            .events()
            .iter()
            .map(|event| event.id.value())
            .collect();
        assert_eq!(ids, vec![0, 2, 1, 3]);
        assert!(Engine::restore(engine.snapshot_state()).is_ok());
    }

    #[test]
    fn failed_advance_rolls_back_prior_due_commits_and_the_control_trace() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        for (request_id, kind) in [
            ("ADVANCE_VALID", "owner_authorized_possession_transfer"),
            ("ADVANCE_WILL_FAIL", "unsupported_effect"),
        ] {
            let effects = if kind == "owner_authorized_possession_transfer" {
                vec![crate::model::DesiredEffect::new(
                    kind,
                    serde_json::json!({
                        "stock_lot_id": "LOT_N1_COIN",
                        "quantity": 1,
                        "target_actor_id": "N2"
                    }),
                )]
            } else {
                vec![crate::model::DesiredEffect::new(
                    kind,
                    serde_json::json!({}),
                )]
            };
            engine
                .submit(ProposedInteraction::new(
                    RequestId::new(request_id),
                    ActorId::new("N1"),
                    effects,
                    Vec::new(),
                    None,
                    None,
                    SimMinute::new(10),
                ))
                .unwrap();
        }
        let mut scheduled = engine.scheduled.to_state();
        let Some(Scheduled {
            payload: EngineTask::Input(second),
            ..
        }) = scheduled.tasks.get_mut(1)
        else {
            panic!("second command should be queued");
        };
        second.request_id = RequestId::new("MISSING_LEDGER_ENTRY");
        engine.scheduled = Scheduler::from_state(engine.now, scheduled).unwrap();
        let before = engine.snapshot_state();

        assert!(matches!(
            engine.advance_to(SimMinute::new(10)),
            Err(EngineError::CorruptRequestLedger)
        ));
        assert_eq!(engine.snapshot_state(), before);
    }

    #[test]
    fn failed_due_now_submit_keeps_its_pending_input_and_world_unchanged() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        let missing_ledger_proposal = ProposedInteraction::new(
            RequestId::new("MISSING_DUE_LEDGER"),
            ActorId::new("N1"),
            vec![crate::model::DesiredEffect::new(
                "unsupported_effect",
                serde_json::json!({}),
            )],
            Vec::new(),
            None,
            None,
            SimMinute::new(0),
        );
        engine
            .scheduled
            .schedule(
                engine.now,
                engine.now,
                EngineTask::Input(missing_ledger_proposal),
            )
            .unwrap();
        let before_world = engine.world().clone();
        let before_event_sequence = engine.next_event_sequence;

        assert!(matches!(
            engine.submit(ProposedInteraction::transfer_possession(
                RequestId::new("DUE_NOW_REMAINS_PENDING"),
                ActorId::new("N1"),
                StockLotId::new("LOT_N1_COIN"),
                1,
                ActorId::new("N2"),
                SimMinute::new(0),
            )),
            Err(EngineError::CorruptRequestLedger)
        ));

        assert_eq!(engine.world(), &before_world);
        assert_eq!(engine.next_event_sequence, before_event_sequence);
        assert!(engine.scheduled.to_state().tasks.len() == 2);
        assert!(matches!(
            engine
                .request_ledger
                .get(&RequestId::new("DUE_NOW_REMAINS_PENDING"))
                .map(|record| &record.status),
            Some(RequestStatus::Pending)
        ));
    }

    #[test]
    fn restore_rejects_transit_task_for_an_actor_other_than_its_request_subject() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new("TRAVEL_SUBJECT"),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                SimMinute::new(0),
            ))
            .unwrap();
        let mut state = engine.snapshot_state();
        let Some(Scheduled {
            payload:
                EngineTask::TransitArrival {
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                    ..
                },
            ..
        }) = state.scheduled.tasks.first_mut()
        else {
            panic!("travel must schedule an arrival");
        };
        *actor_id = ActorId::new("N2");
        let expected_position = Position::InTransit {
            route_id: route_id.clone(),
            origin: origin.clone(),
            destination: destination.clone(),
            departure_minute: *departure_minute,
            arrival_minute: *arrival_minute,
        };
        state
            .world
            .actors_mut_for_engine()
            .get_mut(&ActorId::new("N1"))
            .unwrap()
            .position = Position::AtLocation(origin.clone());
        state
            .world
            .actors_mut_for_engine()
            .get_mut(&ActorId::new("N2"))
            .unwrap()
            .position = expected_position;

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::TransitTaskMismatch)
        ));
    }

    #[test]
    fn restore_rejects_arrival_actor_that_differs_from_its_start_event() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::begin_travel(
                RequestId::new("TRAVEL_ARRIVAL_ACTOR"),
                ActorId::new("N1"),
                RouteId::new("ROUTE_AF"),
                SimMinute::new(0),
            ))
            .unwrap();
        engine.advance_to(SimMinute::new(120)).unwrap();
        let mut state = engine.snapshot_state();
        let WorldEventKind::TravelArrived { actor_id, .. } = &mut state.events[1].kind else {
            panic!("second event should be arrival");
        };
        *actor_id = ActorId::new("N2");

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::InvalidEventLog)
        ));
    }

    #[test]
    fn restore_rejects_known_event_kind_under_an_unsupported_causal_origin() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::transfer_possession(
                RequestId::new("ORIGIN_LAW"),
                ActorId::new("N1"),
                StockLotId::new("LOT_N1_WOOD"),
                1,
                ActorId::new("N2"),
                SimMinute::new(0),
            ))
            .unwrap();
        let mut state = engine.snapshot_state();
        state.events[0].origin = CausalOrigin::Environment;

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::UnsupportedEventProducer)
        ));
    }

    #[test]
    fn restore_rejects_an_event_payload_incompatible_with_its_request_effect() {
        let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
        engine
            .submit(ProposedInteraction::transfer_possession(
                RequestId::new("KIND_EFFECT_MISMATCH"),
                ActorId::new("N1"),
                StockLotId::new("LOT_N1_WOOD"),
                1,
                ActorId::new("N2"),
                SimMinute::new(0),
            ))
            .unwrap();
        let mut state = engine.snapshot_state();
        state.events[0].kind = WorldEventKind::TravelStarted {
            route_id: RouteId::new("ROUTE_AF"),
            origin: crate::model::LocationId::new("A"),
            destination: crate::model::LocationId::new("F"),
            arrival_minute: SimMinute::new(120),
        };

        assert!(matches!(
            Engine::restore(state),
            Err(EngineError::InvalidEventLog)
        ));
    }
}
