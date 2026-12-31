use lwe_sim::engine::{Disposition, Engine, SubmitOutcome};
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::{ActorId, ProposedInteraction, RequestId, RouteId};
use lwe_sim::persistence::{decode_snapshot, encode_snapshot};
use lwe_sim::runtime::SimMinute;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn blocked_snapshot() -> Value {
    let mut engine = Engine::new(load_old_crossing_v0().unwrap()).unwrap();
    let SubmitOutcome::Resolved(result) = engine
        .submit(ProposedInteraction::attempt_travel(
            RequestId::new("R"),
            ActorId::new("N1"),
            RouteId::new("ROUTE_AB"),
            SimMinute::new(0),
        ))
        .unwrap()
    else {
        panic!("expected resolved attempt")
    };
    assert_eq!(result.disposition, Disposition::AttemptFailed);
    serde_json::from_str(&encode_snapshot(&engine).unwrap()).unwrap()
}

fn set_prefix(snapshot: &mut Value, prefix: &str) {
    snapshot["event_log_prefix_utf8"] = json!(prefix);
    snapshot["event_log_prefix_sha256"] = json!(format!("{:x}", Sha256::digest(prefix.as_bytes())));
}

#[test]
fn blocked_attempt_cannot_be_reassigned_to_a_remote_actor() {
    let mut snapshot = blocked_snapshot();
    snapshot["request_ledger"]["R"]["proposal"]["actor_id"] = json!("N4");
    snapshot["input_trace"][0]["payload"]["actor_id"] = json!("N4");
    let prefix = snapshot["event_log_prefix_utf8"].as_str().unwrap();
    let mut event: Value = serde_json::from_str(prefix.trim_end()).unwrap();
    event["actor_id"] = json!("N4");
    let prefix = format!("{}\n", serde_json::to_string(&event).unwrap());
    set_prefix(&mut snapshot, &prefix);
    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}

#[test]
fn blocked_attempt_cannot_lose_its_required_event() {
    let mut snapshot = blocked_snapshot();
    set_prefix(&mut snapshot, "");
    snapshot["event_log_cursor"] = json!(0);
    snapshot["next_event_sequence"] = json!(0);
    snapshot["request_ledger"]["R"]["status"]["resolved"]["event_ids"] = json!([]);
    assert!(decode_snapshot(&snapshot.to_string()).is_err());
}
