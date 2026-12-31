use super::*;

pub(super) struct TransitArrivalTask {
    pub(super) request_id: RequestId,
    pub(super) actor_id: ActorId,
    pub(super) route_id: RouteId,
    pub(super) origin: crate::model::LocationId,
    pub(super) destination: crate::model::LocationId,
    pub(super) departure_minute: SimMinute,
    pub(super) arrival_minute: SimMinute,
    pub(super) start_event_id: EventId,
    pub(super) arrival_event_id: EventId,
}

/// Closed internal change set: only the currently modeled M1 rules can construct these values.
#[derive(Clone)]
pub(super) enum ValidatedChange {
    TravelBlocked {
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        obstacle_id: crate::model::StructureId,
    },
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

pub(super) enum PreparedChange {
    TravelBlocked {
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        obstacle_id: crate::model::StructureId,
        event_id: EventId,
        next_event_sequence: u64,
    },
    BeginTravel {
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        departure_minute: SimMinute,
        arrival_minute: SimMinute,
        start_event_id: EventId,
        arrival_event_id: EventId,
        next_event_sequence: u64,
    },
    TransferPossession {
        request_id: RequestId,
        actor_id: ActorId,
        stock_lot_id: StockLotId,
        quantity: u64,
        target_actor_id: ActorId,
        transferred_lot_id: Option<StockLotId>,
        next_lot_allocator: u64,
        event_id: EventId,
        next_event_sequence: u64,
        legal_owner_id: crate::model::EntityId,
    },
    ArriveTravel {
        actor_id: ActorId,
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        event_id: EventId,
        parent_event_id: EventId,
    },
}

pub(super) enum ChangeError {
    Rejected(&'static str),
    Fatal(EngineError),
}

impl Engine {
    /// Validates a typed change against current facts, then applies the resulting local delta.
    pub(super) fn commit_validated_change(
        &mut self,
        change: ValidatedChange,
        journal: &mut AdvanceJournal,
    ) -> Result<Vec<EventId>, ChangeError> {
        let prepared = self.prepare_change(change).map_err(ChangeError::Rejected)?;
        self.apply_prepared_change(prepared, journal)
            .map(|event_id| vec![event_id])
            .map_err(ChangeError::Fatal)
    }

    fn prepare_change(&self, change: ValidatedChange) -> Result<PreparedChange, &'static str> {
        match change {
            ValidatedChange::TravelBlocked {
                request_id,
                actor_id,
                route_id,
                obstacle_id,
            } => {
                let Some(actor) = self.world.actor(&actor_id) else {
                    return Err("actor_not_found");
                };
                let Position::AtLocation(location) = &actor.position else {
                    return Err("actor_not_at_a_location");
                };
                let Some(route) = self.world.route(&route_id) else {
                    return Err("route_not_found");
                };
                if &route.from != location && !(route.bidirectional && &route.to == location) {
                    return Err("route_does_not_start_here");
                }
                let Some(requirement) = &route.requirement else {
                    return Err("route_not_blocked");
                };
                let Some((condition, _)) = self.world.structure_condition(&obstacle_id) else {
                    return Err("route_not_blocked");
                };
                if requirement.object_id != obstacle_id
                    || condition >= requirement.minimum_condition
                {
                    return Err("route_not_blocked");
                }
                let Some(next_event_sequence) = self.next_event_sequence.checked_add(1) else {
                    return Err("event_id_sequence_exhausted");
                };
                Ok(PreparedChange::TravelBlocked {
                    request_id,
                    actor_id,
                    route_id,
                    obstacle_id,
                    event_id: EventId::new(self.next_event_sequence),
                    next_event_sequence,
                })
            }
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
                let Some(actor) = self.world.actor(&actor_id) else {
                    return Err("actor_not_found");
                };
                if actor.position != Position::AtLocation(origin.clone()) {
                    return Err("actor_position_changed");
                }
                let Some(route) = self.world.route(&route_id) else {
                    return Err("route_not_found");
                };
                let allowed = (route.from == origin && route.to == destination)
                    || (route.bidirectional && route.to == origin && route.from == destination);
                if !allowed {
                    return Err("route_direction_changed");
                }
                if let Some(requirement) = &route.requirement {
                    let Some((condition, _)) =
                        self.world.structure_condition(&requirement.object_id)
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
                let Some(sequence_after_reservation) = self.next_event_sequence.checked_add(2)
                else {
                    return Err("event_id_sequence_exhausted");
                };
                if self.scheduled.next_sequence().checked_add(1).is_none() {
                    return Err("unable_to_schedule_arrival");
                }
                Ok(PreparedChange::BeginTravel {
                    request_id,
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                    start_event_id: EventId::new(self.next_event_sequence),
                    arrival_event_id: EventId::new(self.next_event_sequence + 1),
                    next_event_sequence: sequence_after_reservation,
                })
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
                let Some(source) = self.world.actor(&actor_id) else {
                    return Err("actor_not_found");
                };
                let Position::AtLocation(source_location) = &source.position else {
                    return Err("source_not_at_a_location");
                };
                let Some(target) = self.world.actor(&target_actor_id) else {
                    return Err("recipient_not_found");
                };
                if target.id == actor_id
                    || !matches!(&target.position, Position::AtLocation(location) if location == source_location)
                {
                    return Err("recipient_not_co_located");
                }
                let Some(lot) = self.world.stock_lot(&stock_lot_id) else {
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
                let Some(sequence_after_reservation) = self.next_event_sequence.checked_add(1)
                else {
                    return Err("event_id_sequence_exhausted");
                };
                Ok(PreparedChange::TransferPossession {
                    request_id,
                    actor_id,
                    stock_lot_id,
                    quantity,
                    target_actor_id,
                    transferred_lot_id: expected_id,
                    next_lot_allocator: expected_allocator.unwrap_or(self.next_generated_lot_id),
                    event_id: EventId::new(self.next_event_sequence),
                    next_event_sequence: sequence_after_reservation,
                    legal_owner_id: owner,
                })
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
                    || !self.event_index.contains_key(&parent_event_id)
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
                let Some(actor) = self.world.actor(&actor_id) else {
                    return Err("actor_not_found");
                };
                if actor.position != expected {
                    return Err("stale_travel_arrival");
                }
                Ok(PreparedChange::ArriveTravel {
                    actor_id,
                    route_id,
                    origin,
                    destination,
                    event_id,
                    parent_event_id,
                })
            }
        }
    }

    fn apply_prepared_change(
        &mut self,
        change: PreparedChange,
        journal: &mut AdvanceJournal,
    ) -> Result<EventId, EngineError> {
        let event = match change {
            PreparedChange::TravelBlocked {
                request_id,
                actor_id,
                route_id,
                obstacle_id,
                event_id,
                next_event_sequence,
            } => {
                self.next_event_sequence = next_event_sequence;
                WorldEvent {
                    id: event_id,
                    at_minute: self.now,
                    origin: CausalOrigin::ActorAction,
                    actor_id: Some(actor_id),
                    request_id: Some(request_id),
                    parent_event_ids: Vec::new(),
                    kind: WorldEventKind::TravelBlocked {
                        route_id,
                        obstacle_id,
                    },
                }
            }
            PreparedChange::BeginTravel {
                request_id,
                actor_id,
                route_id,
                origin,
                destination,
                departure_minute,
                arrival_minute,
                start_event_id,
                arrival_event_id,
                next_event_sequence,
            } => {
                let task = EngineTask::TransitArrival {
                    request_id: request_id.clone(),
                    actor_id: actor_id.clone(),
                    route_id: route_id.clone(),
                    origin: origin.clone(),
                    destination: destination.clone(),
                    departure_minute,
                    arrival_minute,
                    start_event_id,
                    arrival_event_id,
                };
                self.scheduled
                    .schedule_logged(self.now, arrival_minute, task, &mut journal.scheduler)
                    .map_err(EngineError::Schedule)?;
                let previous = self
                    .world
                    .replace_actor_position_for_engine(
                        &actor_id,
                        Position::InTransit {
                            route_id: route_id.clone(),
                            origin: origin.clone(),
                            destination: destination.clone(),
                            departure_minute,
                            arrival_minute,
                        },
                    )
                    .ok_or(EngineError::TransactionInvariantViolation)?;
                journal.undo.push(EngineUndo::ActorPosition {
                    actor_id: actor_id.clone(),
                    previous,
                });
                self.next_event_sequence = next_event_sequence;
                WorldEvent {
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
                }
            }
            PreparedChange::TransferPossession {
                request_id,
                actor_id,
                stock_lot_id,
                quantity,
                target_actor_id,
                transferred_lot_id,
                next_lot_allocator,
                event_id,
                next_event_sequence,
                legal_owner_id,
            } => {
                let Some(source_lot) = self.world.stock_lot(&stock_lot_id).cloned() else {
                    return Err(EngineError::TransactionInvariantViolation);
                };
                if transferred_lot_id.is_some() {
                    let remaining = source_lot
                        .quantity
                        .checked_sub(quantity)
                        .ok_or(EngineError::TransactionInvariantViolation)?;
                    let updated_source = StockLot {
                        quantity: remaining,
                        ..source_lot.clone()
                    };
                    let previous = self
                        .world
                        .replace_stock_lot_for_engine(updated_source)
                        .ok_or(EngineError::TransactionInvariantViolation)?;
                    journal.undo.push(EngineUndo::StockLot {
                        lot_id: stock_lot_id.clone(),
                        previous: Some(previous),
                    });
                    let new_lot_id = transferred_lot_id
                        .as_ref()
                        .ok_or(EngineError::TransactionInvariantViolation)?;
                    self.world
                        .insert_stock_lot_for_engine(StockLot {
                            id: new_lot_id.clone(),
                            resource: source_lot.resource,
                            quantity,
                            holder_id: target_actor_id.entity_id(),
                            legal_owner_id: legal_owner_id.clone(),
                        })
                        .map_err(|_| EngineError::TransactionInvariantViolation)?;
                    journal.undo.push(EngineUndo::StockLot {
                        lot_id: new_lot_id.clone(),
                        previous: None,
                    });
                    self.next_generated_lot_id = next_lot_allocator;
                } else {
                    let updated_source = StockLot {
                        holder_id: target_actor_id.entity_id(),
                        ..source_lot
                    };
                    let previous = self
                        .world
                        .replace_stock_lot_for_engine(updated_source)
                        .ok_or(EngineError::TransactionInvariantViolation)?;
                    journal.undo.push(EngineUndo::StockLot {
                        lot_id: stock_lot_id.clone(),
                        previous: Some(previous),
                    });
                }
                self.next_event_sequence = next_event_sequence;
                WorldEvent {
                    id: event_id,
                    at_minute: self.now,
                    origin: CausalOrigin::ActorAction,
                    actor_id: Some(actor_id),
                    request_id: Some(request_id),
                    parent_event_ids: Vec::new(),
                    kind: WorldEventKind::StockPossessionTransferred {
                        stock_lot_id,
                        transferred_lot_id,
                        quantity,
                        target_actor_id,
                        legal_owner_id,
                    },
                }
            }
            PreparedChange::ArriveTravel {
                actor_id,
                route_id,
                origin,
                destination,
                event_id,
                parent_event_id,
            } => {
                let previous = self
                    .world
                    .replace_actor_position_for_engine(
                        &actor_id,
                        Position::AtLocation(destination.clone()),
                    )
                    .ok_or(EngineError::TransactionInvariantViolation)?;
                journal.undo.push(EngineUndo::ActorPosition {
                    actor_id: actor_id.clone(),
                    previous,
                });
                WorldEvent {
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
                }
            }
        };
        let id = event.id;
        self.append_event(event, journal);
        Ok(id)
    }

    fn append_event(&mut self, event: WorldEvent, journal: &mut AdvanceJournal) {
        let index = self.events.len();
        journal.appended_event_ids.push(event.id);
        self.event_index.insert(event.id, index);
        self.events.push(event);
    }

    pub(super) fn next_lot_id_candidate(&self) -> Option<(StockLotId, u64)> {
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

    pub(super) fn process_arrival(
        &mut self,
        task: TransitArrivalTask,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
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
        let parent_event_id = task.start_event_id;
        let Some(parent_index) = self.event_index.get(&parent_event_id).copied() else {
            return Err(EngineError::InvalidEventLog);
        };
        let parent = &self.events[parent_index];
        if parent.request_id.as_ref() != Some(&task.request_id)
            || parent.actor_id.as_ref() != Some(&task.actor_id)
            || parent.origin != CausalOrigin::ActorAction
            || !matches!(
                &parent.kind,
                WorldEventKind::TravelStarted {
                    route_id,
                    origin,
                    destination,
                    arrival_minute,
                } if route_id == &task.route_id
                    && origin == &task.origin
                    && destination == &task.destination
                    && arrival_minute == &task.arrival_minute
            )
        {
            return Err(EngineError::InvalidEventLog);
        }
        self.commit_validated_change(
            ValidatedChange::ArriveTravel {
                actor_id: task.actor_id,
                route_id: task.route_id,
                origin: task.origin,
                destination: task.destination,
                departure_minute: task.departure_minute,
                arrival_minute: task.arrival_minute,
                event_id: task.arrival_event_id,
                parent_event_id,
            },
            journal,
        )
        .map_err(|error| match error {
            ChangeError::Rejected(_) => EngineError::InvalidEventLog,
            ChangeError::Fatal(error) => error,
        })?;
        Ok(())
    }
}
