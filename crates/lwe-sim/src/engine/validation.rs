use super::*;
use std::collections::BTreeSet;

pub(super) fn validate_bootstrap(bootstrap: &WorldBootstrap) -> Result<(), EngineError> {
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
    if bootstrap
        .world
        .actors()
        .values()
        .any(|actor| matches!(actor.position, Position::InTransit { .. }))
    {
        return Err(EngineError::UnsupportedBootstrapTransit);
    }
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

pub(super) fn validate_agent_private_state(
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

pub(super) fn validate_pending_requests(
    ledger: &BTreeMap<RequestId, RequestRecord>,
    scheduled: &Scheduler<EngineTask>,
) -> Result<(), EngineError> {
    let mut queued_inputs: BTreeMap<&RequestId, usize> = BTreeMap::new();
    for task in scheduled.iter() {
        if let EngineTask::Input(proposal) = &task.payload {
            let count = queued_inputs.entry(&proposal.request_id).or_insert(0_usize);
            *count += 1;
            let Some(record) = ledger.get(&proposal.request_id) else {
                return Err(EngineError::CorruptRequestLedger);
            };
            if &record.proposal != proposal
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

pub(super) fn validate_input_trace(
    input_trace: &[InputTraceRecord],
    start_minute: SimMinute,
    now: SimMinute,
    ledger: &BTreeMap<RequestId, RequestRecord>,
) -> Result<(), EngineError> {
    let mut cursor = start_minute;
    let mut first_submissions: BTreeMap<&RequestId, &ProposedInteraction> = BTreeMap::new();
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
                    first_submissions.insert(&proposal.request_id, proposal);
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

pub(super) fn validate_transit_tasks(
    world: &WorldState,
    scheduled: &Scheduler<EngineTask>,
    ledger: &BTreeMap<RequestId, RequestRecord>,
    events: &[WorldEvent],
) -> Result<(), EngineError> {
    let mut event_by_id = BTreeMap::new();
    for event in events {
        if event_by_id.insert(event.id, event).is_some() {
            return Err(EngineError::InvalidEventLog);
        }
    }

    let mut arrivals: BTreeMap<&ActorId, usize> = BTreeMap::new();
    for task in scheduled.iter() {
        if let EngineTask::TransitArrival {
            request_id,
            actor_id,
            route_id,
            origin,
            destination,
            departure_minute,
            arrival_minute,
            start_event_id,
            arrival_event_id: _,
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
            let Some(started_event) = event_by_id.get(start_event_id) else {
                return Err(EngineError::TransitTaskMismatch);
            };
            let started_event_matches = started_event.origin == CausalOrigin::ActorAction
                && started_event.actor_id.as_ref() == Some(actor_id)
                && started_event.request_id.as_ref() == Some(request_id)
                && started_event.at_minute == *departure_minute
                && matches!(
                    &started_event.kind,
                    WorldEventKind::TravelStarted {
                        route_id: event_route,
                        origin: event_origin,
                        destination: event_destination,
                        arrival_minute: event_arrival,
                    } if event_route == route_id
                        && event_origin == origin
                        && event_destination == destination
                        && event_arrival == arrival_minute
                );
            let request_succeeded = ledger.get(request_id).is_some_and(|record| {
                matches!(
                    &record.status,
                    RequestStatus::Resolved(resolution)
                        if resolution.disposition == Disposition::Succeeded
                ) && record.proposal.actor_id == *actor_id
            });
            if !started_event_matches || !request_succeeded {
                return Err(EngineError::TransitTaskMismatch);
            }
            let count = arrivals.entry(actor_id).or_insert(0);
            *count += 1;
        }
    }
    for actor in world.actors().values() {
        match &actor.position {
            Position::AtLocation(_) if arrivals.contains_key(&actor.id) => {
                return Err(EngineError::TransitTaskMismatch);
            }
            Position::AtLocation(_) => {}
            Position::InTransit { .. } => {
                if arrivals.get(&actor.id) != Some(&1) {
                    return Err(EngineError::TransitTaskMismatch);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn validate_events(
    events: &[WorldEvent],
    ledger: &BTreeMap<RequestId, RequestRecord>,
    world: &WorldState,
    now: SimMinute,
) -> Result<(), EngineError> {
    let mut event_by_id = BTreeMap::new();
    let mut event_ids_by_request: BTreeMap<&RequestId, Vec<EventId>> = BTreeMap::new();
    let mut events_by_parent: BTreeMap<EventId, Vec<&WorldEvent>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut previous_time = SimMinute::new(0);
    for event in events {
        if event.at_minute > now
            || event.at_minute < previous_time
            || event_by_id.contains_key(&event.id)
        {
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
            let valid_status = match &record.status {
                RequestStatus::Scheduled(_) => {
                    matches!(
                        event.kind,
                        WorldEventKind::RepairStarted { .. }
                            | WorldEventKind::MessageStarted { .. }
                    )
                }
                RequestStatus::Resolved(r) => {
                    r.disposition == Disposition::Succeeded
                        || (r.disposition == Disposition::Interrupted
                            && matches!(
                                event.kind,
                                WorldEventKind::RepairStarted { .. }
                                    | WorldEventKind::MessageStarted { .. }
                            ))
                        || (r.disposition == Disposition::AttemptFailed
                            && matches!(event.kind, WorldEventKind::TravelBlocked { .. }))
                }
                RequestStatus::Pending => false,
            };
            if event
                .actor_id
                .as_ref()
                .is_some_and(|actor_id| &record.proposal.actor_id != actor_id)
                || !valid_status
            {
                return Err(EngineError::InvalidEventLog);
            }
        }
        validate_current_event_producer(event, &event_by_id, ledger, world)?;
        for parent_id in &event.parent_event_ids {
            events_by_parent.entry(*parent_id).or_default().push(event);
        }
        if let Some(request_id) = &event.request_id {
            event_ids_by_request
                .entry(request_id)
                .or_default()
                .push(event.id);
        }
        event_by_id.insert(event.id, event);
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
            let has_arrival = events_by_parent.get(&event.id).is_some_and(|arrivals| {
                arrivals.iter().any(|arrival| {
                    arrival.at_minute == *arrival_minute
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
                })
            });
            if !has_arrival {
                return Err(EngineError::InvalidEventLog);
            }
        }
    }
    for (request_id, record) in ledger {
        let resolution = match &record.status {
            RequestStatus::Resolved(r) | RequestStatus::Scheduled(r) => r,
            RequestStatus::Pending => continue,
        };
        let expected_ids = event_ids_by_request
            .get(request_id)
            .map_or(&[][..], Vec::as_slice);
        if resolution.event_ids.as_slice() != expected_ids {
            return Err(EngineError::InvalidEventLog);
        }
    }
    Ok(())
}

/// Checks this release's event producers separately from generic causal structure.
/// The origin enum can represent future causes, but M1 has no producer for them.
fn validate_current_event_producer(
    event: &WorldEvent,
    event_by_id: &BTreeMap<EventId, &WorldEvent>,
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
                    "begin_travel" | "attempt_travel",
                ) => {
                    if record
                        .proposal
                        .method_hint
                        .as_deref()
                        .is_some_and(|method| method != effect.kind)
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
                }
                (
                    WorldEventKind::TravelBlocked {
                        route_id,
                        obstacle_id,
                    },
                    "attempt_travel",
                ) => {
                    let Ok(payload) =
                        serde_json::from_value::<TravelPayload>(effect.payload.clone())
                    else {
                        return Err(EngineError::InvalidEventLog);
                    };
                    let Some(route) = world.route(route_id) else {
                        return Err(EngineError::InvalidEventLog);
                    };
                    let Some(requirement) = &route.requirement else {
                        return Err(EngineError::InvalidEventLog);
                    };
                    if record
                        .proposal
                        .method_hint
                        .as_deref()
                        .is_some_and(|method| method != effect.kind)
                        || payload.route_id != *route_id
                        || requirement.object_id != *obstacle_id
                        || !event.parent_event_ids.is_empty()
                        || !matches!(&record.status, RequestStatus::Resolved(result) if result.disposition == Disposition::AttemptFailed)
                    {
                        return Err(EngineError::InvalidEventLog);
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
                    if transferred_lot_id.as_ref() == Some(stock_lot_id) {
                        return Err(EngineError::InvalidEventLog);
                    }
                }
                (WorldEventKind::StructureObserved { .. }, "observe_structure")
                | (WorldEventKind::MessageStarted { .. }, "tell_condition") => {
                    if record
                        .proposal
                        .method_hint
                        .as_deref()
                        .is_some_and(|method| method != effect.kind)
                        || !event.parent_event_ids.is_empty()
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                }
                (WorldEventKind::RepairStarted { .. }, "start_repair")
                | (WorldEventKind::ConsumptionGranted { .. }, "grant_consumption")
                | (WorldEventKind::ConsumptionRevoked { .. }, "revoke_consumption") => {
                    if record
                        .proposal
                        .method_hint
                        .as_deref()
                        .is_some_and(|method| method != effect.kind)
                        || !event.parent_event_ids.is_empty()
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                }
                (WorldEventKind::SaleOffered { terms }, "offer_sale") => {
                    let parsed =
                        serde_json::from_value::<crate::model::SaleTerms>(effect.payload.clone())
                            .map_err(|_| EngineError::InvalidEventLog)?;
                    if &parsed != terms
                        || record
                            .proposal
                            .method_hint
                            .as_deref()
                            .is_some_and(|method| method != effect.kind)
                        || !event.parent_event_ids.is_empty()
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                }
                (WorldEventKind::SaleAccepted { offer_id, .. }, "accept_offer") => {
                    let parsed =
                        serde_json::from_value::<serde_json::Value>(effect.payload.clone())
                            .map_err(|_| EngineError::InvalidEventLog)?;
                    if parsed.get("offer_id").and_then(|v| v.as_str()) != Some(offer_id.as_str())
                        || record
                            .proposal
                            .method_hint
                            .as_deref()
                            .is_some_and(|method| method != effect.kind)
                        || !event.parent_event_ids.is_empty()
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                }
                (WorldEventKind::GiftOffered { .. }, "offer_gift")
                | (WorldEventKind::GiftAccepted { .. }, "accept_offer")
                | (WorldEventKind::OfferCanceled { .. }, "cancel_offer")
                | (WorldEventKind::PossessionTaken { .. }, "take_possession") => {
                    if record
                        .proposal
                        .method_hint
                        .as_deref()
                        .is_some_and(|method| method != effect.kind)
                        || !event.parent_event_ids.is_empty()
                    {
                        return Err(EngineError::InvalidEventLog);
                    }
                }
                _ => return Err(EngineError::InvalidEventLog),
            }
        }
        CausalOrigin::PhysicalProcess
            if matches!(
                event.kind,
                WorldEventKind::MessageDelivered { .. } | WorldEventKind::MessageInterrupted { .. }
            ) =>
        {
            let [parent] = event.parent_event_ids.as_slice() else {
                return Err(EngineError::InvalidEventLog);
            };
            if event.actor_id.is_some()
                || event.request_id.is_some()
                || !event_by_id
                    .get(parent)
                    .is_some_and(|e| matches!(e.kind, WorldEventKind::MessageStarted { .. }))
            {
                return Err(EngineError::InvalidEventLog);
            }
        }
        CausalOrigin::PhysicalProcess
            if matches!(
                event.kind,
                WorldEventKind::RepairCheckpoint { .. }
                    | WorldEventKind::RepairStageCompleted { .. }
                    | WorldEventKind::RepairInterrupted { .. }
            ) =>
        {
            let [parent_id] = event.parent_event_ids.as_slice() else {
                return Err(EngineError::InvalidEventLog);
            };
            if event.actor_id.is_some()
                || event.request_id.is_some()
                || !event_by_id
                    .get(parent_id)
                    .is_some_and(|e| matches!(e.kind, WorldEventKind::RepairStarted { .. }))
            {
                return Err(EngineError::InvalidEventLog);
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
            let Some(parent) = event_by_id.get(parent_id) else {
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

pub(super) fn validate_event_allocator(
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
    for task in scheduled.iter() {
        if let EngineTask::TransitArrival {
            arrival_event_id, ..
        } = &task.payload
        {
            if !ids.insert(*arrival_event_id) {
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
