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
        ValidatedChange::BeginTravel {
            request_id: RequestId::new("ROLLBACK_START"),
            actor_id: ActorId::new("N1"),
            route_id: RouteId::new("MISSING_ROUTE"),
            origin: crate::model::LocationId::new("OLD_CROSSING_A"),
            destination: crate::model::LocationId::new("OLD_CROSSING_F"),
            departure_minute: SimMinute::new(0),
            arrival_minute: SimMinute::new(120),
        },
        ValidatedChange::TransferPossession {
            request_id: RequestId::new("ROLLBACK_TRANSFER"),
            actor_id: ActorId::new("N1"),
            stock_lot_id: StockLotId::new("LOT_N1_WOOD"),
            quantity: u64::MAX,
            target_actor_id: ActorId::new("N2"),
            transferred_lot_id: None,
            next_lot_allocator: None,
        },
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
    ];

    let mut candidate = engine;
    let before = candidate.snapshot_state();
    let mut journal = AdvanceJournal::new(&candidate);
    for change in cases {
        assert!(
            candidate
                .commit_validated_change(change, &mut journal)
                .is_err()
        );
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
    for proposal in [
        ProposedInteraction::begin_travel(
            RequestId::new("ADVANCE_TRAVEL"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(10),
        ),
        ProposedInteraction::transfer_possession(
            RequestId::new("ADVANCE_PARTIAL_TRANSFER"),
            ActorId::new("N2"),
            StockLotId::new("LOT_N2_GRAIN"),
            1,
            ActorId::new("N3"),
            SimMinute::new(10),
        ),
        ProposedInteraction::new(
            RequestId::new("ADVANCE_WILL_FAIL"),
            ActorId::new("N1"),
            vec![crate::model::DesiredEffect::new(
                "unsupported_effect",
                serde_json::json!({}),
            )],
            Vec::new(),
            None,
            None,
            SimMinute::new(10),
        ),
    ] {
        engine.submit(proposal).unwrap();
    }
    let mut scheduled = engine.scheduled.to_state();
    let Some(Scheduled {
        payload: EngineTask::Input(second),
        ..
    }) = scheduled.tasks.get_mut(2)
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
    assert!(engine.event_index.is_empty());

    let mut repaired_queue = engine.scheduled.to_state();
    let Some(Scheduled {
        payload: EngineTask::Input(repaired),
        ..
    }) = repaired_queue.tasks.get_mut(2)
    else {
        panic!("third command should remain queued after rollback");
    };
    repaired.request_id = RequestId::new("ADVANCE_WILL_FAIL");
    engine.scheduled = Scheduler::from_state(engine.now, repaired_queue).unwrap();
    engine.advance_to(SimMinute::new(10)).unwrap();

    let generated_lot_id = StockLotId::new("LOT_M1_0000000000000000");
    assert_eq!(
        engine.world.stock_lot(&generated_lot_id).unwrap().quantity,
        1
    );
    assert!(
        engine
            .world
            .entities()
            .contains(&generated_lot_id.entity_id())
    );
    assert_eq!(engine.next_generated_lot_id, 1);
    assert_eq!(
        engine.event_index,
        engine
            .events
            .iter()
            .enumerate()
            .map(|(index, event)| (event.id, index))
            .collect()
    );

    engine.advance_to(SimMinute::new(130)).unwrap();
    assert_eq!(
        engine.event_index,
        engine
            .events
            .iter()
            .enumerate()
            .map(|(index, event)| (event.id, index))
            .collect()
    );
    assert_eq!(
        engine
            .events
            .iter()
            .map(|event| event.id.value())
            .collect::<Vec<_>>(),
        vec![0, 2, 1]
    );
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
    state.world.replace_actor_position_for_engine(
        &ActorId::new("N1"),
        Position::AtLocation(origin.clone()),
    );
    state
        .world
        .replace_actor_position_for_engine(&ActorId::new("N2"), expected_position);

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

#[test]
fn exhausted_partial_lot_allocator_rejects_without_world_or_event_mutation() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    engine.next_generated_lot_id = u64::MAX;
    let before_world = engine.world().clone();
    let before_events = engine.events().to_vec();
    let SubmitOutcome::Resolved(resolution) = engine
        .submit(ProposedInteraction::transfer_possession(
            RequestId::new("R_LOT_ALLOCATOR_EXHAUSTED"),
            ActorId::new("N1"),
            StockLotId::new("LOT_N1_WOOD"),
            1,
            ActorId::new("N2"),
            SimMinute::new(0),
        ))
        .unwrap()
    else {
        panic!("same-minute transfer should resolve");
    };
    assert_eq!(resolution.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(engine.world(), &before_world);
    assert_eq!(engine.events(), before_events);
    assert_eq!(
        engine
            .world()
            .total_quantity(&crate::model::ResourceId::new("wood")),
        Some(12)
    );
    assert_eq!(engine.next_generated_lot_id, u64::MAX);
    assert!(matches!(
        engine.request_ledger[&resolution.request_id].status,
        RequestStatus::Resolved(_)
    ));
}

#[test]
fn travel_cannot_partially_commit_when_two_event_ids_would_overflow() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    engine.next_event_sequence = u64::MAX - 1;
    let before_world = engine.world().clone();
    let SubmitOutcome::Resolved(resolution) = engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("R_EVENT_ALLOCATOR_EXHAUSTED"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap()
    else {
        panic!("same-minute travel should resolve");
    };
    assert_eq!(resolution.disposition, Disposition::RejectedBeforeAttempt);
    assert_eq!(engine.world(), &before_world);
    assert!(engine.events().is_empty());
    assert_eq!(engine.next_event_sequence, u64::MAX - 1);
    assert!(engine.scheduled.iter().next().is_none());
    assert!(matches!(
        engine.request_ledger[&resolution.request_id].status,
        RequestStatus::Resolved(_)
    ));
}

#[test]
fn pending_arrival_uses_explicit_start_event_id_when_reserved_id_has_a_gap() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    engine
        .submit(ProposedInteraction::begin_travel(
            RequestId::new("GAP"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AF"),
            SimMinute::new(0),
        ))
        .unwrap();
    let mut scheduled = engine.scheduled.to_state();
    let EngineTask::TransitArrival {
        arrival_event_id, ..
    } = &mut scheduled.tasks[0].payload
    else {
        panic!("expected arrival");
    };
    *arrival_event_id = EventId::new(5);
    engine.scheduled = Scheduler::from_state(engine.now, scheduled).unwrap();
    engine.next_event_sequence = 6;
    engine.advance_to(SimMinute::new(300)).unwrap();
    let arrival = engine
        .events()
        .iter()
        .find(|event| matches!(event.kind, WorldEventKind::TravelArrived { .. }))
        .unwrap();
    assert_eq!(arrival.id, EventId::new(5));
    assert_eq!(arrival.parent_event_ids, vec![EventId::new(0)]);
}

#[test]
fn failed_advance_restores_knowledge_and_all_other_state() {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let observe = |id: &str, actor: &str, minute| {
        ProposedInteraction::observe_structure(
            RequestId::new(id),
            ActorId::new(actor),
            crate::model::StructureId::new("BRIDGE"),
            SimMinute::new(minute),
        )
    };
    engine.submit(observe("EXISTING", "N1", 0)).unwrap();
    for (id, actor, minute) in [
        ("N1_A", "N1", 1),
        ("N2_A", "N2", 2),
        ("N1_B", "N1", 3),
        ("N2_B", "N2", 4),
        ("FAIL", "N1", 5),
    ] {
        assert!(matches!(
            engine.submit(observe(id, actor, minute)).unwrap(),
            SubmitOutcome::Pending { .. }
        ));
    }
    assert_eq!(engine.knowledge_of(&ActorId::new("N1")).len(), 1);
    assert!(!engine.knowledge.contains_key(&ActorId::new("N2")));
    // Four observations can commit before the fifth exhausts the event allocator.
    engine.next_event_sequence = u64::MAX - 4;
    let before = crate::persistence::encode_snapshot(&engine).unwrap();
    assert_eq!(
        engine.advance_to(SimMinute::new(5)),
        Err(EngineError::TransactionInvariantViolation)
    );
    assert!(
        crate::persistence::encode_snapshot(&engine).unwrap() == before,
        "rollback must restore the complete snapshot"
    );
    assert_eq!(engine.knowledge_of(&ActorId::new("N1")).len(), 1);
    assert!(!engine.knowledge.contains_key(&ActorId::new("N2")));
}
