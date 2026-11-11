#[path = "support/args.rs"]
mod args;

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use lwe_sim::engine::Engine;
use lwe_sim::fixture::load_old_crossing_v0;
use lwe_sim::model::Position;
use lwe_sim::persistence::{
    decode_inputs_jsonl, decode_snapshot, encode_events_jsonl, encode_snapshot,
};
use lwe_sim::runtime::SimMinute;
use serde_json::{Value, json};

const USAGE: &str = "Usage: cargo run -p lwe-sim --example old_crossing -- [OPTIONS]\n\
\nOptions:\n\
  --until MINUTE          Advance inclusively to this minute; default is max(120, current time)\n\
  --inputs PATH           Read ordered InputTraceRecord JSONL before applying any record\n\
  --snapshot-in PATH      Restore a versioned snapshot instead of the reference fixture\n\
  --snapshot-out PATH     Write a snapshot after replay and time advancement\n\
  --events-out PATH       Write actual world events as JSONL\n\
  --help                  Show this help\n\
\nWithout --snapshot-in, --inputs is a full trace from the reference fixture. With\n\
--snapshot-in, --inputs is the trace suffix after that snapshot's input cursor.\n";

fn main() -> ExitCode {
    match run(std::env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("old_crossing: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: impl IntoIterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let options = args::parse_args(arguments)?;
    if options.help {
        io::stdout().lock().write_all(USAGE.as_bytes())?;
        return Ok(());
    }

    // Decode the complete external trace before creating or mutating the engine.
    let input_records = match &options.inputs {
        Some(path) => {
            let text = read_text(path, "input trace")?;
            Some(decode_inputs_jsonl(&text)?)
        }
        None => None,
    };

    let mut engine = match &options.snapshot_in {
        Some(path) => {
            let text = read_text(path, "snapshot")?;
            decode_snapshot(&text)?
        }
        None => {
            let fixture = load_old_crossing_v0().map_err(|error| {
                io::Error::other(format!("cannot load the reference fixture: {error:?}"))
            })?;
            Engine::new(fixture)?
        }
    };

    if let Some(records) = input_records {
        for record in records {
            engine.apply_input_record(record)?;
        }
    }

    let target_minute = args::resolve_until(options.until_minute, engine.now().value())?;
    engine.advance_to(SimMinute::new(target_minute))?;

    let world_output = objective_world_view(&engine);
    writeln!(
        io::stdout().lock(),
        "{}",
        serde_json::to_string_pretty(&world_output)?
    )?;

    if let Some(path) = &options.snapshot_out {
        write_text(path, &encode_snapshot(&engine)?, "snapshot")?;
    }
    if let Some(path) = &options.events_out {
        write_text(path, &encode_events_jsonl(&engine)?, "event log")?;
    }

    Ok(())
}

fn read_text(path: &Path, description: &str) -> Result<String, io::Error> {
    fs::read_to_string(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("cannot read {description} {}: {error}", path.display()),
        )
    })
}

fn write_text(path: &Path, contents: &str, description: &str) -> Result<(), io::Error> {
    fs::write(path, contents).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("cannot write {description} {}: {error}", path.display()),
        )
    })
}

fn objective_world_view(engine: &Engine) -> Value {
    let world = engine.world();

    json!({
        "now_minute": engine.now().value(),
        "locations": world.locations().values().map(|location| json!({
            "id": location.id.as_str(),
            "name": &location.name,
        })).collect::<Vec<_>>(),
        "routes": world.routes().values().map(|route| json!({
            "id": route.id.as_str(),
            "from": route.from.as_str(),
            "to": route.to.as_str(),
            "bidirectional": route.bidirectional,
            "duration_minutes": route.duration_minutes.value(),
            "requirement": route.requirement.as_ref().map(|requirement| json!({
                "object_id": requirement.object_id.as_str(),
                "minimum_condition": requirement.minimum_condition,
            })),
        })).collect::<Vec<_>>(),
        "structures": world.structures().values().map(|structure| json!({
            "id": structure.id.as_str(),
            "kind": &structure.kind,
            "condition": structure.condition,
            "max_condition": structure.max_condition,
            "spans_route_id": structure.spans_route_id.as_str(),
        })).collect::<Vec<_>>(),
        "actors": world.actors().values().map(|actor| json!({
            "id": actor.id.as_str(),
            "name": &actor.name,
            "kind": &actor.kind,
            "position": position_view(&actor.position),
        })).collect::<Vec<_>>(),
        "stock_lots": world.stock_lots().values().map(|lot| json!({
            "id": lot.id.as_str(),
            "resource": lot.resource.as_str(),
            "quantity": lot.quantity,
            "holder_id": lot.holder_id.as_str(),
            "legal_owner_id": lot.legal_owner_id.as_str(),
        })).collect::<Vec<_>>(),
    })
}

fn position_view(position: &Position) -> Value {
    match position {
        Position::AtLocation(location_id) => json!({"at_location": location_id.as_str()}),
        Position::InTransit {
            route_id,
            origin,
            destination,
            departure_minute,
            arrival_minute,
        } => json!({
            "in_transit": {
                "route_id": route_id.as_str(),
                "origin": origin.as_str(),
                "destination": destination.as_str(),
                "departure_minute": departure_minute.value(),
                "arrival_minute": arrival_minute.value(),
            }
        }),
    }
}
