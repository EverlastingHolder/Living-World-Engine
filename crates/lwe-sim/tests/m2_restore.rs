mod m2_support;

use lwe_sim::engine::{
    Disposition, Engine, EngineError, RepairStatus, SubmitOutcome, WorldEventKind,
};
use lwe_sim::model::{
    ActorId, ProposedInteraction, RequestId, ResourceId, RouteId, StockLotId, StructureId,
};
use lwe_sim::persistence::{
    decode_inputs_jsonl, decode_snapshot, encode_inputs_jsonl, encode_snapshot,
};
use lwe_sim::runtime::SimMinute;
use serde_json::{Value, json};

fn minute(n: u64) -> SimMinute {
    SimMinute::new(n)
}

fn start(id: &str, at: u64) -> ProposedInteraction {
    ProposedInteraction::start_repair(
        RequestId::new(id),
        ActorId::new("N1"),
        StructureId::new("BRIDGE"),
        minute(at),
    )
}

fn permission(id: &str, grant: bool, at: u64) -> ProposedInteraction {
    let args = (
        RequestId::new(id),
        ActorId::new("N3"),
        ActorId::new("N1"),
        StockLotId::new("LOT_N3_WOOD"),
        minute(at),
    );
    if grant {
        ProposedInteraction::grant_consumption(args.0, args.1, args.2, args.3, args.4)
    } else {
        ProposedInteraction::revoke_consumption(args.0, args.1, args.2, args.3, args.4)
    }
}

fn submit(e: &mut Engine, p: ProposedInteraction, expected: Disposition) {
    assert_eq!(m2_support::resolve(e, p).disposition, expected);
}

fn condition(e: &Engine) -> u16 {
    e.world()
        .structure_condition(&StructureId::new("BRIDGE"))
        .unwrap()
        .0
}

fn wood(e: &Engine) -> u64 {
    e.world().total_quantity(&ResourceId::new("wood")).unwrap()
}

fn step(e: &mut Engine, index: usize) {
    match index {
        0 => submit(
            e,
            ProposedInteraction::attempt_travel(
                RequestId::new("BLOCKED"),
                ActorId::new("N3"),
                RouteId::new("ROUTE_AB"),
                minute(0),
            ),
            Disposition::AttemptFailed,
        ),
        1 => submit(
            e,
            ProposedInteraction::transfer_possession(
                RequestId::new("LOAN_N3"),
                ActorId::new("N3"),
                StockLotId::new("LOT_N3_WOOD"),
                1,
                ActorId::new("N1"),
                minute(0),
            ),
            Disposition::Succeeded,
        ),
        2 => m2_support::gift(e, "G_P", "P", "N1", "LOT_P_WOOD", 3),
        3 => submit(e, permission("GRANT", true, 0), Disposition::Succeeded),
        4 => assert!(matches!(
            e.submit(ProposedInteraction::attempt_travel(
                RequestId::new("OPEN"),
                ActorId::new("N3"),
                RouteId::new("ROUTE_AB"),
                minute(511)
            ))
            .unwrap(),
            SubmitOutcome::Pending { .. }
        )),
        5 => assert!(matches!(
            e.submit(start("OLD", 0)).unwrap(),
            SubmitOutcome::Scheduled { .. }
        )),
        6 => e.advance_to(minute(30)).unwrap(),
        7 => {
            submit(e, permission("REVOKE", false, 30), Disposition::Succeeded);
            assert_eq!(
                e.repair(&StructureId::new("BRIDGE")).unwrap().status,
                RepairStatus::Interrupted
            );
        }
        8 => submit(e, permission("REGRANT", true, 30), Disposition::Succeeded),
        9 => submit(e, start("OLD", 0), Disposition::Interrupted),
        10 => {
            assert!(matches!(
                e.submit(start("RESUME", 30)).unwrap(),
                SubmitOutcome::Scheduled { .. }
            ));
            assert_eq!(e.repair(&StructureId::new("BRIDGE")).unwrap().generation, 2);
        }
        11 => assert_eq!(
            e.submit(start("RESUME", 31)),
            Err(EngineError::RequestIdConflict)
        ),
        12 => {
            e.advance_to(minute(60)).unwrap();
            assert_eq!(
                (condition(e), wood(e)),
                (40, 12),
                "old due cannot spend or progress"
            );
            submit(e, start("OLD", 0), Disposition::Interrupted);
            assert!(matches!(
                e.submit(start("RESUME", 30)).unwrap(),
                SubmitOutcome::Scheduled { .. }
            ));
        }
        13 => {
            e.advance_to(minute(90)).unwrap();
            assert_eq!((condition(e), wood(e)), (45, 11));
        }
        14 => {
            e.advance_to(minute(150)).unwrap();
            assert_eq!((condition(e), wood(e)), (50, 10));
        }
        15 => {
            e.advance_to(minute(210)).unwrap();
            assert_eq!((condition(e), wood(e)), (55, 9));
        }
        16 => {
            e.advance_to(minute(270)).unwrap();
            assert_eq!((condition(e), wood(e)), (60, 9));
        }
        17 => assert!(matches!(
            e.submit(start("SECOND", 270)).unwrap(),
            SubmitOutcome::Scheduled { .. }
        )),
        18 => {
            e.advance_to(minute(330)).unwrap();
            assert_eq!((condition(e), wood(e)), (65, 8));
        }
        19 => {
            e.advance_to(minute(390)).unwrap();
            assert_eq!((condition(e), wood(e)), (70, 7));
        }
        20 => {
            e.advance_to(minute(450)).unwrap();
            assert_eq!((condition(e), wood(e)), (75, 6));
        }
        21 => {
            e.advance_to(minute(510)).unwrap();
            assert_eq!((condition(e), wood(e)), (80, 6));
        }
        22 => {
            e.advance_to(minute(511)).unwrap();
            assert!(matches!(
                e.events().last().unwrap().kind,
                WorldEventKind::TravelStarted { .. }
            ));
        }
        23 => e.advance_to(minute(541)).unwrap(),
        24 => {
            e.advance_to(minute(10_000)).unwrap();
            assert_eq!((condition(e), wood(e)), (80, 6));
            assert_eq!(
                e.events()
                    .iter()
                    .filter(|v| matches!(v.kind, WorldEventKind::RepairCheckpoint { .. }))
                    .count(),
                8
            );
        }
        _ => unreachable!(),
    }
}

fn compare(a: &Engine, b: &Engine) {
    assert_eq!(a.now(), b.now());
    assert_eq!(a.world(), b.world());
    assert_eq!(a.events(), b.events());
    assert_eq!(a.input_trace(), b.input_trace());
    assert_eq!(a.diagnostics(), b.diagnostics());
    assert_eq!(
        a.repair(&StructureId::new("BRIDGE")),
        b.repair(&StructureId::new("BRIDGE"))
    );
    // Includes queue and sequence, RNG, ledger, grants, plans, counters and event bytes.
    assert_eq!(encode_snapshot(a).unwrap(), encode_snapshot(b).unwrap());
}

#[test]
fn repeated_restore_and_ordered_replay_preserve_interactions() {
    let mut continuous = m2_support::engine();
    let mut restored = m2_support::engine();
    for index in 0..=24 {
        step(&mut continuous, index);
        step(&mut restored, index);
        compare(&continuous, &restored);
        // Interrupted generation with stale due, active first stage, boundary, active second stage.
        if [8, 13, 16, 18].contains(&index) {
            restored = decode_snapshot(&encode_snapshot(&restored).unwrap()).unwrap();
            compare(&continuous, &restored);
        }
    }
    let trace = encode_inputs_jsonl(&continuous).unwrap();
    let mut replay = m2_support::engine();
    for record in decode_inputs_jsonl(&trace).unwrap() {
        replay.apply_input_record(record).unwrap();
    }
    compare(&continuous, &replay);
}

fn at_step(index: usize) -> Engine {
    let mut e = m2_support::engine();
    for i in 0..=index {
        step(&mut e, i);
    }
    e
}

fn snapshot(e: &Engine) -> Value {
    serde_json::from_str(&encode_snapshot(e).unwrap()).unwrap()
}

fn reject(value: &Value, path: &str, replacement: Value) {
    let mut forged = value.clone();
    *forged
        .pointer_mut(path)
        .unwrap_or_else(|| panic!("missing {path}")) = replacement;
    assert!(
        decode_snapshot(&forged.to_string()).is_err(),
        "accepted forged {path}"
    );
}

#[test]
fn rejects_forged_work_queue_rights_and_allocators() {
    // At minute 30 both the interrupted generation's old timer and the new timer exist.
    let e = at_step(10);
    let value = snapshot(&e);
    decode_snapshot(&value.to_string()).unwrap();
    assert_eq!(value["scheduled_queue"][0]["due"], 60);
    assert_eq!(value["scheduled_queue"][1]["due"], 90);
    for (path, replacement) in [
        ("/scheduled_queue/0/due", json!(61)),
        ("/scheduled_queue/0/payload/payload/generation", json!(2)),
        ("/scheduled_queue/1/payload/payload/generation", json!(1)),
        ("/active_works/BRIDGE/generation", json!(3)),
        ("/active_works/BRIDGE/start_event", json!(0)),
        ("/active_works/BRIDGE/plan/0/0/1", json!(2)),
        ("/consumption_grants/LOT_N3_WOOD/owner", json!("P")),
        ("/consumption_grants/LOT_N3_WOOD/holder", json!("N2")),
        ("/next_sequence", json!(100)),
        ("/next_event_sequence", json!(100)),
        ("/next_generated_lot_id", json!(100)),
        ("/rng_state_hex", json!("0000000000000001")),
        ("/rng_draw_count", json!(100)),
    ] {
        reject(&value, path, replacement);
    }

    let later = snapshot(&at_step(13));
    reject(
        &later,
        "/active_works/BRIDGE/completed_checkpoints",
        json!(2),
    );
    reject(&later, "/active_works/BRIDGE/condition", json!(50));
    reject(
        &later,
        "/world_facts/stock_lots/LOT_N1_WOOD/quantity",
        json!(2),
    );
}

#[test]
fn rejects_missing_history_and_old_versions() {
    use lwe_sim::persistence::SnapshotError;
    use sha2::{Digest, Sha256};

    let value = snapshot(&at_step(13));
    let mut missing_actor = value.clone();
    assert!(
        missing_actor["world_facts"]["actors"]
            .as_object_mut()
            .unwrap()
            .remove("N3")
            .is_some()
    );
    assert!(decode_snapshot(&missing_actor.to_string()).is_err());

    let mut missing_event = value.clone();
    let prefix = missing_event["event_log_prefix_utf8"].as_str().unwrap();
    let mut lines: Vec<_> = prefix.split_inclusive('\n').map(str::to_owned).collect();
    assert!(lines.len() > 2);
    lines.remove(1);
    let prefix = lines.concat();
    missing_event["event_log_prefix_utf8"] = json!(prefix);
    missing_event["event_log_prefix_sha256"] =
        json!(format!("{:x}", Sha256::digest(prefix.as_bytes())));
    missing_event["event_log_cursor"] = json!(lines.len());
    assert!(decode_snapshot(&missing_event.to_string()).is_err());

    let mut old = value.clone();
    old["schema_version"] = json!("lwe.snapshot.v3");
    assert!(
        matches!(decode_snapshot(&old.to_string()), Err(SnapshotError::UnsupportedSchemaVersion(v)) if v == "lwe.snapshot.v3")
    );
    let mut old_rules = value;
    old_rules["engine_ruleset_version"] = json!("lwe-m1-rules-v3");
    assert!(matches!(
        decode_snapshot(&old_rules.to_string()),
        Err(SnapshotError::UnsupportedRulesetVersion(_))
    ));
}

#[test]
fn spent_permission_is_not_needed_for_the_unpaid_checkpoint() {
    let mut e = at_step(15);
    assert_eq!((condition(&e), wood(&e)), (55, 9));
    let lot = e
        .world()
        .stock_lot(&StockLotId::new("LOT_N3_WOOD"))
        .unwrap();
    assert_eq!(lot.quantity, 0);
    submit(
        &mut e,
        permission("REVOKE_SPENT", false, 210),
        Disposition::Succeeded,
    );
    assert_eq!(
        e.repair(&StructureId::new("BRIDGE")).unwrap().status,
        RepairStatus::Scheduled
    );
    let mut restored = decode_snapshot(&encode_snapshot(&e).unwrap()).unwrap();
    for engine in [&mut e, &mut restored] {
        engine.advance_to(minute(270)).unwrap();
        assert_eq!((condition(engine), wood(engine)), (60, 9));
        assert_eq!(
            engine.repair(&StructureId::new("BRIDGE")).unwrap().status,
            RepairStatus::Completed
        );
    }
    compare(&e, &restored);
}

#[test]
fn loss_of_planned_stock_survives_restore_without_stale_spending() {
    let mut e = at_step(13);
    let take = |id, actor, holder, at| {
        ProposedInteraction::take_possession(
            RequestId::new(id),
            ActorId::new(actor),
            ActorId::new(holder),
            StockLotId::new("LOT_N3_WOOD"),
            1,
            minute(at),
        )
    };
    submit(
        &mut e,
        take("TAKEN", "N3", "N1", 90),
        Disposition::Succeeded,
    );
    assert_eq!(
        e.repair(&StructureId::new("BRIDGE")).unwrap().status,
        RepairStatus::Interrupted
    );
    let mut restored = decode_snapshot(&encode_snapshot(&e).unwrap()).unwrap();
    for engine in [&mut e, &mut restored] {
        engine.advance_to(minute(91)).unwrap();
        submit(
            engine,
            take("RETURNED", "N1", "N3", 91),
            Disposition::Succeeded,
        );
        submit(
            engine,
            permission("NEW_GRANT", true, 91),
            Disposition::Succeeded,
        );
        assert!(matches!(
            engine.submit(start("NEW_WORK", 91)).unwrap(),
            SubmitOutcome::Scheduled { .. }
        ));
        engine.advance_to(minute(150)).unwrap();
        assert_eq!((condition(engine), wood(engine)), (45, 11));
        engine.advance_to(minute(151)).unwrap();
        assert_eq!((condition(engine), wood(engine)), (50, 10));
        engine.advance_to(minute(271)).unwrap();
        assert_eq!((condition(engine), wood(engine)), (60, 9));
    }
    compare(&e, &restored);
}

#[test]
fn conversation_and_interrupted_delivery_restore_with_active_work() {
    use lwe_sim::engine::KnowledgeSource;
    let mut continuous = m2_support::funded_builder();
    let mut restored = m2_support::funded_builder();
    for phase in 0..5 {
        for e in [&mut continuous, &mut restored] {
            match phase {
                0 => {
                    assert!(matches!(
                        e.submit(start("WORK", 0)).unwrap(),
                        SubmitOutcome::Scheduled { .. }
                    ));
                    submit(
                        e,
                        ProposedInteraction::observe_structure(
                            RequestId::new("OBS"),
                            ActorId::new("N1"),
                            StructureId::new("BRIDGE"),
                            minute(0),
                        ),
                        Disposition::Succeeded,
                    );
                    assert!(matches!(
                        e.submit(ProposedInteraction::tell_condition(
                            RequestId::new("TELL"),
                            ActorId::new("N1"),
                            ActorId::new("N2"),
                            StructureId::new("BRIDGE"),
                            40,
                            minute(0)
                        ))
                        .unwrap(),
                        SubmitOutcome::Scheduled { .. }
                    ));
                }
                1 => {
                    e.advance_to(minute(1)).unwrap();
                    let news = &e.knowledge_of(&ActorId::new("N2"))[0];
                    assert_eq!(news.source, KnowledgeSource::ToldBy(ActorId::new("N1")));
                    assert_eq!(
                        (news.condition, news.observed_at, news.received_at),
                        (40, Some(minute(0)), minute(1))
                    );
                }
                2 => {
                    assert!(matches!(
                        e.submit(ProposedInteraction::tell_condition(
                            RequestId::new("INTERRUPT"),
                            ActorId::new("N1"),
                            ActorId::new("N2"),
                            StructureId::new("BRIDGE"),
                            40,
                            minute(1)
                        ))
                        .unwrap(),
                        SubmitOutcome::Scheduled { .. }
                    ));
                    submit(
                        e,
                        ProposedInteraction::begin_travel(
                            RequestId::new("LEAVE"),
                            ActorId::new("N2"),
                            RouteId::new("ROUTE_AF"),
                            minute(1),
                        ),
                        Disposition::Succeeded,
                    );
                }
                3 => {
                    e.advance_to(minute(2)).unwrap();
                    assert_eq!(e.knowledge_of(&ActorId::new("N2")).len(), 1);
                    submit(
                        e,
                        ProposedInteraction::tell_condition(
                            RequestId::new("INTERRUPT"),
                            ActorId::new("N1"),
                            ActorId::new("N2"),
                            StructureId::new("BRIDGE"),
                            40,
                            minute(1),
                        ),
                        Disposition::Interrupted,
                    );
                }
                4 => {
                    e.advance_to(minute(1000)).unwrap();
                    assert_eq!(e.knowledge_of(&ActorId::new("N2")).len(), 1);
                    assert_eq!((condition(e), wood(e)), (60, 9));
                }
                _ => unreachable!(),
            }
        }
        compare(&continuous, &restored);
        if phase < 4 {
            restored = decode_snapshot(&encode_snapshot(&restored).unwrap()).unwrap();
            compare(&continuous, &restored);
        }
    }
}

#[test]
fn rejects_fabricated_well_formed_knowledge() {
    let mut e = m2_support::engine();
    submit(
        &mut e,
        ProposedInteraction::observe_structure(
            RequestId::new("OBS"),
            ActorId::new("N1"),
            StructureId::new("BRIDGE"),
            minute(0),
        ),
        Disposition::Succeeded,
    );
    let value = snapshot(&e);
    reject(&value, "/knowledge/N1/0/condition", json!(80));
    let mut forged = value.clone();
    let record = forged["knowledge"]["N1"][0].clone();
    forged["knowledge"]["N2"] = json!([record]);
    assert!(decode_snapshot(&forged.to_string()).is_err());
}

#[test]
fn rejects_unknown_fields_in_typed_m2_snapshot_records() {
    let mut e = at_step(13);
    submit(
        &mut e,
        ProposedInteraction::observe_structure(
            RequestId::new("OBS"),
            ActorId::new("N1"),
            StructureId::new("BRIDGE"),
            minute(90),
        ),
        Disposition::Succeeded,
    );
    assert!(matches!(
        e.submit(ProposedInteraction::tell_condition(
            RequestId::new("TELL"),
            ActorId::new("N1"),
            ActorId::new("N2"),
            StructureId::new("BRIDGE"),
            45,
            minute(90)
        ))
        .unwrap(),
        SubmitOutcome::Scheduled { .. }
    ));
    let value = snapshot(&e);
    for path in [
        "/knowledge/N1/0",
        "/messages/TELL",
        "/active_works/BRIDGE",
        "/consumption_grants/LOT_N3_WOOD",
        "/scheduled_queue/0",
        "/scheduled_queue/0/payload",
        "/scheduled_queue/0/payload/payload",
    ] {
        let mut forged = value.clone();
        let record = forged
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("missing {path}"));
        record
            .as_object_mut()
            .unwrap()
            .insert("injected_source".into(), json!("extra"));
        let error = decode_snapshot(&forged.to_string())
            .err()
            .expect("unknown field accepted");
        assert!(
            matches!(error, lwe_sim::persistence::SnapshotError::InvalidJson(ref cause)
            if (cause.contains("unknown field") || cause.contains("expected \"kind\" or \"payload\"")) && cause.contains("injected_source")),
            "{path}: {error}"
        );
    }
}

#[test]
fn opaque_private_data_keeps_unknown_fields() {
    let mut value = snapshot(&m2_support::engine());
    value["agent_private_state"]["agents"]["N1"] =
        json!({"injected_source": {"nested": [1, 2, 3]}});
    value["bootstrap"]["metadata"]["initial_agent_private_state"]["agents"]["N1"] =
        json!({"initial": {"unknown": [4, 5]}});
    let restored = decode_snapshot(&value.to_string()).unwrap();
    assert_eq!(
        snapshot(&restored)["bootstrap"]["metadata"]["initial_agent_private_state"]["agents"]["N1"],
        value["bootstrap"]["metadata"]["initial_agent_private_state"]["agents"]["N1"]
    );
    assert_eq!(
        snapshot(&restored)["agent_private_state"]["agents"]["N1"],
        value["agent_private_state"]["agents"]["N1"]
    );
}
