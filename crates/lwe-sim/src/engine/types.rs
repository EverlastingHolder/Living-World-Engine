use crate::model::{
    ActorId, EntityId, ProposedInteraction, RequestId, RouteId, StockLotId, WorldValidationError,
};
use crate::runtime::{RestoreError, ScheduleError, SimMinute};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
pub enum WorldEventKind {
    TravelStarted {
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        arrival_minute: SimMinute,
    },
    TravelBlocked {
        route_id: RouteId,
        obstacle_id: crate::model::StructureId,
    },
    TravelArrived {
        actor_id: ActorId,
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
    },
    StructureObserved {
        structure_id: crate::model::StructureId,
        condition: u16,
    },
    MessageStarted {
        recipient_id: ActorId,
        structure_id: crate::model::StructureId,
        condition: u16,
    },
    MessageDelivered {
        recipient_id: ActorId,
        structure_id: crate::model::StructureId,
    },
    MessageInterrupted {
        recipient_id: ActorId,
    },
    RepairStarted {
        structure_id: crate::model::StructureId,
        generation: u64,
    },
    RepairCheckpoint {
        structure_id: crate::model::StructureId,
        generation: u64,
        checkpoint: u16,
    },
    RepairStageCompleted {
        structure_id: crate::model::StructureId,
        generation: u64,
    },
    RepairInterrupted {
        structure_id: crate::model::StructureId,
        generation: u64,
    },
    ConsumptionGranted {
        holder_id: ActorId,
        lot_id: StockLotId,
    },
    ConsumptionRevoked {
        holder_id: ActorId,
        lot_id: StockLotId,
    },
    SaleOffered {
        terms: crate::model::SaleTerms,
    },
    SaleAccepted {
        offer_id: RequestId,
        goods_lot_id: Option<StockLotId>,
        payment_lot_id: Option<StockLotId>,
    },
    GiftOffered {
        recipient_id: ActorId,
        lot_id: StockLotId,
        quantity: u64,
    },
    OfferCanceled {
        offer_id: RequestId,
    },
    GiftAccepted {
        offer_id: RequestId,
        lot_id: StockLotId,
        transferred_lot_id: Option<StockLotId>,
        quantity: u64,
        recipient_id: ActorId,
    },
    PossessionTaken {
        lot_id: StockLotId,
        transferred_lot_id: Option<StockLotId>,
        quantity: u64,
        holder_id: ActorId,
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
    AttemptFailed,
    Interrupted,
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
#[serde(deny_unknown_fields)]
pub enum SubmitOutcome {
    Pending { request_id: RequestId },
    Scheduled { request_id: RequestId },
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
#[serde(deny_unknown_fields)]
pub(crate) enum EngineTask {
    Input(ProposedInteraction),
    MessageDelivery {
        request_id: RequestId,
    },
    RepairCheckpoint {
        structure_id: crate::model::StructureId,
        generation: u64,
    },
    TransitArrival {
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        origin: crate::model::LocationId,
        destination: crate::model::LocationId,
        departure_minute: SimMinute,
        arrival_minute: SimMinute,
        start_event_id: EventId,
        arrival_event_id: EventId,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RequestStatus {
    Pending,
    Scheduled(OperationResolution),
    Resolved(OperationResolution),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RequestRecord {
    pub proposal: ProposedInteraction,
    pub status: RequestStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    InvalidWorld(WorldValidationError),
    InvalidRngState,
    InvalidBootstrap,
    UnsupportedBootstrapTransit,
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
    TransactionInvariantViolation,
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
            Self::UnsupportedBootstrapTransit => formatter
                .write_str("bootstrap transit requires a scheduled arrival and causal history"),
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
            Self::TransactionInvariantViolation => {
                formatter.write_str("validated world transaction could not be applied")
            }
            Self::UnsupportedEventProducer => {
                formatter.write_str("event cause and kind are unsupported by the current M1 rules")
            }
        }
    }
}

impl std::error::Error for EngineError {}
