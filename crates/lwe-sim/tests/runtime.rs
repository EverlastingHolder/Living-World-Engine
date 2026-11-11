use lwe_sim::runtime::{
    RNG_ALGORITHM_ID, RestoreError, ScheduleError, Scheduled, Scheduler, SchedulerState, Sequence,
    SimMinute, SplitMix64,
};

fn minute(value: u64) -> SimMinute {
    SimMinute::new(value)
}

#[test]
fn due_tasks_are_popped_inclusively_and_in_due_sequence_order() {
    let mut scheduler = Scheduler::new();
    let first = scheduler
        .schedule(minute(0), minute(12), "late first")
        .unwrap();
    let second = scheduler.schedule(minute(0), minute(7), "early").unwrap();
    let third = scheduler
        .schedule(minute(0), minute(12), "late second")
        .unwrap();

    assert_eq!(scheduler.peek_due_inclusive(minute(6)), None);
    assert_eq!(scheduler.pop_due_inclusive(minute(6)), None);
    assert_eq!(
        scheduler.peek_due_inclusive(minute(7)).unwrap().sequence,
        second
    );
    assert_eq!(
        scheduler.pop_due_inclusive(minute(7)).unwrap().payload,
        "early"
    );
    assert_eq!(
        scheduler.peek_due_inclusive(minute(12)).unwrap().sequence,
        first
    );
    assert_eq!(
        scheduler.pop_due_inclusive(minute(12)).unwrap().payload,
        "late first"
    );
    assert_eq!(
        scheduler.pop_due_inclusive(minute(12)).unwrap().sequence,
        third
    );
    assert_eq!(scheduler.pop_due_inclusive(minute(12)), None);
}

#[test]
fn equal_due_time_uses_insertion_sequence_without_payload_priority() {
    let mut scheduler = Scheduler::new();
    let earlier = scheduler.schedule(minute(4), minute(20), 99_u8).unwrap();
    let later = scheduler.schedule(minute(4), minute(20), 0_u8).unwrap();

    assert!(earlier < later);
    assert_eq!(
        scheduler.pop_due_inclusive(minute(20)).unwrap().sequence,
        earlier
    );
    assert_eq!(
        scheduler.pop_due_inclusive(minute(20)).unwrap().sequence,
        later
    );
}

#[test]
fn scheduling_in_the_past_fails_without_changing_state() {
    let mut scheduler = Scheduler::new();
    scheduler
        .schedule(minute(2), minute(5), "existing")
        .unwrap();
    let before = scheduler.to_state();

    assert_eq!(
        scheduler.schedule(minute(6), minute(5), "rejected"),
        Err(ScheduleError::DueBeforeNow)
    );
    assert_eq!(scheduler.to_state(), before);
}

#[test]
fn sequence_overflow_fails_without_inserting_or_advancing_state() {
    let mut scheduler = Scheduler::from_state(
        minute(0),
        SchedulerState {
            next_sequence: Sequence::new(u64::MAX),
            tasks: Vec::<Scheduled<&str>>::new(),
        },
    )
    .unwrap();
    let before = scheduler.to_state();

    assert_eq!(
        scheduler.schedule(minute(0), minute(0), "cannot assign"),
        Err(ScheduleError::SequenceOverflow)
    );
    assert_eq!(scheduler.to_state(), before);
}

#[test]
fn restoring_sorts_tasks_but_preserves_sequence_gaps_and_next_sequence() {
    let state = SchedulerState {
        next_sequence: Sequence::new(18),
        tasks: vec![
            Scheduled {
                due: minute(9),
                sequence: Sequence::new(17),
                payload: "second due",
            },
            Scheduled {
                due: minute(3),
                sequence: Sequence::new(4),
                payload: "first due",
            },
            Scheduled {
                due: minute(3),
                sequence: Sequence::new(12),
                payload: "same due, later sequence",
            },
        ],
    };

    let scheduler = Scheduler::from_state(minute(3), state).unwrap();
    let restored = scheduler.to_state();

    assert_eq!(restored.next_sequence, Sequence::new(18));
    assert_eq!(restored.tasks[0].sequence, Sequence::new(4));
    assert_eq!(restored.tasks[1].sequence, Sequence::new(12));
    assert_eq!(restored.tasks[2].sequence, Sequence::new(17));
    assert_eq!(
        scheduler.peek_due_inclusive(minute(3)).unwrap().payload,
        "first due"
    );
}

#[test]
fn restoration_rejects_task_due_before_restored_now() {
    let result = Scheduler::from_state(
        minute(5),
        SchedulerState {
            next_sequence: Sequence::new(2),
            tasks: vec![Scheduled {
                due: minute(4),
                sequence: Sequence::new(1),
                payload: "overdue",
            }],
        },
    );

    assert_eq!(result.unwrap_err(), RestoreError::DueBeforeNow);
}

#[test]
fn restoration_rejects_duplicate_sequences() {
    let result = Scheduler::from_state(
        minute(0),
        SchedulerState {
            next_sequence: Sequence::new(3),
            tasks: vec![
                Scheduled {
                    due: minute(1),
                    sequence: Sequence::new(1),
                    payload: "one",
                },
                Scheduled {
                    due: minute(2),
                    sequence: Sequence::new(1),
                    payload: "two",
                },
            ],
        },
    );

    assert_eq!(result.unwrap_err(), RestoreError::DuplicateSequence);
}

#[test]
fn restoration_rejects_sequence_not_below_next_sequence() {
    let result = Scheduler::from_state(
        minute(0),
        SchedulerState {
            next_sequence: Sequence::new(7),
            tasks: vec![Scheduled {
                due: minute(1),
                sequence: Sequence::new(7),
                payload: "invalid",
            }],
        },
    );

    assert_eq!(result.unwrap_err(), RestoreError::SequenceNotBelowNext);
}

#[test]
fn splitmix64_v1_matches_fixture_seed_golden_vectors() {
    assert_eq!(RNG_ALGORITHM_ID, "splitmix64_v1");
    let mut rng = SplitMix64::from_state(0x0000_0000_0135_2BB6, 0);
    let vectors = [
        (0xC727_63A1_9774_4B14, 0x9E37_79B9_807F_A7CB),
        (0x39AC_FE02_8341_86B7, 0x3C6E_F372_FFCA_23E0),
        (0x7696_5E95_CD31_BEE0, 0xDAA6_6D2C_7F14_9FF5),
        (0xBA11_91D4_66DF_2775, 0x78DD_E6E5_FE5F_1C0A),
    ];

    for (index, (expected_output, expected_state)) in vectors.into_iter().enumerate() {
        assert_eq!(rng.next_u64().unwrap(), expected_output);
        assert_eq!(rng.state(), expected_state);
        assert_eq!(rng.draw_count(), index as u64 + 1);
    }
}

#[test]
fn splitmix_draw_count_overflow_leaves_rng_state_unchanged() {
    let mut rng = SplitMix64::from_state(0x0000_0000_0135_2BB6, u64::MAX);
    let state_before = rng.state();
    let draws_before = rng.draw_count();

    assert!(rng.next_u64().is_err());
    assert_eq!(rng.state(), state_before);
    assert_eq!(rng.draw_count(), draws_before);
}

#[test]
fn scheduler_state_serializes_and_round_trips_as_json() {
    let mut scheduler = Scheduler::new();
    scheduler.schedule(minute(0), minute(9), 27_u16).unwrap();
    scheduler.schedule(minute(0), minute(3), 14_u16).unwrap();
    let state = scheduler.to_state();

    let json = serde_json::to_string(&state).unwrap();
    let decoded: SchedulerState<u16> = serde_json::from_str(&json).unwrap();

    assert_eq!(decoded, state);
}

#[test]
fn splitmix_snapshot_serializes_algorithm_state_as_hex_and_preserves_draw_count() {
    let rng = SplitMix64::from_state(0x0000_0000_0135_2BB6, 23);

    let json = serde_json::to_string(&rng).unwrap();
    assert!(json.contains("\"rng_algorithm_id\":\"splitmix64_v1\""));
    assert!(json.contains("\"rng_state_hex\":\"0000000001352BB6\""));
    assert!(json.contains("\"rng_draw_count\":23"));
    assert!(!json.contains("\"state\":"));

    let decoded: SplitMix64 = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.state(), rng.state());
    assert_eq!(decoded.draw_count(), rng.draw_count());
}
