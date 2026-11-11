use std::collections::BTreeSet;
use std::error::Error;
use std::ffi::OsString;
use std::fmt::{Display, Formatter};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CliOptions {
    pub help: bool,
    pub until_minute: Option<u64>,
    pub inputs: Option<PathBuf>,
    pub snapshot_in: Option<PathBuf>,
    pub snapshot_out: Option<PathBuf>,
    pub events_out: Option<PathBuf>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum CliError {
    MissingValue(&'static str),
    EmptyPath(&'static str),
    InvalidUntil(String),
    TargetBeforeCurrent {
        target_minute: u64,
        current_minute: u64,
    },
    UnknownOption(OsString),
    DuplicateOption(&'static str),
}

#[derive(Clone, Copy)]
enum Flag {
    Help,
    Until,
    Inputs,
    SnapshotIn,
    SnapshotOut,
    EventsOut,
}

impl Flag {
    const fn name(self) -> &'static str {
        match self {
            Self::Help => "--help",
            Self::Until => "--until",
            Self::Inputs => "--inputs",
            Self::SnapshotIn => "--snapshot-in",
            Self::SnapshotOut => "--snapshot-out",
            Self::EventsOut => "--events-out",
        }
    }
}

impl Display for CliError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingValue(option) => write!(formatter, "{option} requires a value"),
            Self::EmptyPath(option) => write!(formatter, "{option} requires a non-empty path"),
            Self::InvalidUntil(value) => {
                write!(
                    formatter,
                    "invalid --until minute {value:?}; expected a non-negative integer"
                )
            }
            Self::TargetBeforeCurrent {
                target_minute,
                current_minute,
            } => write!(
                formatter,
                "--until {target_minute} precedes current simulation minute {current_minute}"
            ),
            Self::UnknownOption(option) => {
                write!(formatter, "unknown option {:?}", option.to_string_lossy())
            }
            Self::DuplicateOption(option) => {
                write!(formatter, "{option} may only be provided once")
            }
        }
    }
}

impl Error for CliError {}

pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<CliOptions, CliError> {
    let mut options = CliOptions::default();
    let mut seen = BTreeSet::new();
    let mut args = args.into_iter();

    while let Some(argument) = args.next() {
        let flag = match argument.to_str() {
            Some("--help") => Flag::Help,
            Some("--until") => Flag::Until,
            Some("--inputs") => Flag::Inputs,
            Some("--snapshot-in") => Flag::SnapshotIn,
            Some("--snapshot-out") => Flag::SnapshotOut,
            Some("--events-out") => Flag::EventsOut,
            _ => return Err(CliError::UnknownOption(argument)),
        };

        if !seen.insert(flag.name()) {
            return Err(CliError::DuplicateOption(flag.name()));
        }

        match flag {
            Flag::Help => options.help = true,
            Flag::Until => {
                let value = next_value(&mut args, flag.name())?;
                let parsed = value
                    .to_str()
                    .and_then(|value| value.parse::<u64>().ok())
                    .ok_or_else(|| CliError::InvalidUntil(value.to_string_lossy().into_owned()))?;
                options.until_minute = Some(parsed);
            }
            Flag::Inputs => options.inputs = Some(next_path(&mut args, flag.name())?),
            Flag::SnapshotIn => options.snapshot_in = Some(next_path(&mut args, flag.name())?),
            Flag::SnapshotOut => options.snapshot_out = Some(next_path(&mut args, flag.name())?),
            Flag::EventsOut => options.events_out = Some(next_path(&mut args, flag.name())?),
        }
    }

    Ok(options)
}

/// Resolves the default horizon without moving a loaded simulation backwards.
pub fn resolve_until(requested: Option<u64>, current_minute: u64) -> Result<u64, CliError> {
    let target_minute = requested.unwrap_or(120_u64.max(current_minute));
    if target_minute < current_minute {
        return Err(CliError::TargetBeforeCurrent {
            target_minute,
            current_minute,
        });
    }
    Ok(target_minute)
}

fn next_value(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<OsString, CliError> {
    args.next().ok_or(CliError::MissingValue(flag))
}

fn next_path(
    args: &mut impl Iterator<Item = OsString>,
    flag: &'static str,
) -> Result<PathBuf, CliError> {
    let value = next_value(args, flag)?;
    if value.is_empty() {
        return Err(CliError::EmptyPath(flag));
    }
    Ok(PathBuf::from(value))
}
