//! Domain values and objective world facts for the first simulator slice.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::runtime::SimMinute;
use serde_json::Value;

macro_rules! string_id {
    ($name:ident) => {
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self::new(value)
            }
        }
    };
}

string_id!(ActorId);
string_id!(LocationId);
string_id!(RouteId);
string_id!(StructureId);
string_id!(StockLotId);
string_id!(RequestId);
string_id!(ResourceId);
string_id!(EntityId);

macro_rules! id_to_entity {
    ($($name:ident),+ $(,)?) => {
        $(
            impl $name {
                pub fn entity_id(&self) -> EntityId {
                    EntityId::new(self.as_str())
                }
            }
        )+
    };
}

id_to_entity!(ActorId, LocationId, RouteId, StructureId, StockLotId);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DesiredEffect {
    pub kind: String,
    pub payload: Value,
}

impl DesiredEffect {
    pub fn new(kind: impl Into<String>, payload: Value) -> Self {
        Self {
            kind: kind.into(),
            payload,
        }
    }
}

/// Open proposal envelope. Only a small subset of effects has an M1 rule.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProposedInteraction {
    pub request_id: RequestId,
    pub actor_id: ActorId,
    pub desired_effects: Vec<DesiredEffect>,
    pub referenced_entities: Vec<EntityId>,
    pub method_hint: Option<String>,
    pub preconditions_from_actor_view: Option<Value>,
    pub submitted_at_minute: SimMinute,
}

impl ProposedInteraction {
    pub fn new(
        request_id: RequestId,
        actor_id: ActorId,
        desired_effects: Vec<DesiredEffect>,
        referenced_entities: Vec<EntityId>,
        method_hint: Option<String>,
        preconditions_from_actor_view: Option<Value>,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self {
            request_id,
            actor_id,
            desired_effects,
            referenced_entities,
            method_hint,
            preconditions_from_actor_view,
            submitted_at_minute,
        }
    }

    pub fn begin_travel(
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self {
            request_id,
            actor_id,
            desired_effects: vec![DesiredEffect::new(
                "begin_travel",
                serde_json::json!({"route_id": route_id.as_str()}),
            )],
            referenced_entities: vec![route_id.entity_id()],
            method_hint: Some("begin_travel".to_owned()),
            preconditions_from_actor_view: None,
            submitted_at_minute,
        }
    }

    pub fn attempt_travel(
        request_id: RequestId,
        actor_id: ActorId,
        route_id: RouteId,
        submitted_at_minute: SimMinute,
    ) -> Self {
        let mut proposal = Self::begin_travel(request_id, actor_id, route_id, submitted_at_minute);
        proposal.desired_effects[0].kind = "attempt_travel".to_owned();
        proposal.method_hint = Some("attempt_travel".to_owned());
        proposal
    }

    pub fn observe_structure(
        request_id: RequestId,
        actor_id: ActorId,
        structure_id: StructureId,
        at: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "observe_structure",
            serde_json::json!({"structure_id":structure_id}),
            at,
        )
    }

    pub fn tell_condition(
        request_id: RequestId,
        actor_id: ActorId,
        recipient_id: ActorId,
        structure_id: StructureId,
        condition: u16,
        at: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "tell_condition",
            serde_json::json!({"recipient_id":recipient_id,"structure_id":structure_id,"condition":condition}),
            at,
        )
    }

    pub fn start_repair(
        request_id: RequestId,
        actor_id: ActorId,
        structure_id: StructureId,
        at: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "start_repair",
            serde_json::json!({"structure_id":structure_id}),
            at,
        )
    }

    pub fn grant_consumption(
        request_id: RequestId,
        actor_id: ActorId,
        holder_id: ActorId,
        lot_id: StockLotId,
        at: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "grant_consumption",
            serde_json::json!({"holder_id":holder_id,"lot_id":lot_id}),
            at,
        )
    }

    pub fn revoke_consumption(
        request_id: RequestId,
        actor_id: ActorId,
        holder_id: ActorId,
        lot_id: StockLotId,
        at: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "revoke_consumption",
            serde_json::json!({"holder_id":holder_id,"lot_id":lot_id}),
            at,
        )
    }

    pub fn offer_sale(
        request_id: RequestId,
        actor_id: ActorId,
        terms: SaleTerms,
        at: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "offer_sale",
            serde_json::json!(terms),
            at,
        )
    }

    pub fn offer_gift(
        request_id: RequestId,
        actor_id: ActorId,
        recipient_id: ActorId,
        lot_id: StockLotId,
        quantity: u64,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "offer_gift",
            serde_json::json!({"recipient_id":recipient_id,"lot_id":lot_id,"quantity":quantity}),
            submitted_at_minute,
        )
    }

    pub fn accept_offer(
        request_id: RequestId,
        actor_id: ActorId,
        offer_id: RequestId,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "accept_offer",
            serde_json::json!({"offer_id":offer_id}),
            submitted_at_minute,
        )
    }

    pub fn cancel_offer(
        request_id: RequestId,
        actor_id: ActorId,
        offer_id: RequestId,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "cancel_offer",
            serde_json::json!({"offer_id":offer_id}),
            submitted_at_minute,
        )
    }

    pub fn take_possession(
        request_id: RequestId,
        actor_id: ActorId,
        holder_id: ActorId,
        lot_id: StockLotId,
        quantity: u64,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self::stock_proposal(
            request_id,
            actor_id,
            "take_possession",
            serde_json::json!({"holder_id":holder_id,"lot_id":lot_id,"quantity":quantity}),
            submitted_at_minute,
        )
    }

    fn stock_proposal(
        request_id: RequestId,
        actor_id: ActorId,
        kind: &str,
        payload: Value,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self::new(
            request_id,
            actor_id,
            vec![DesiredEffect::new(kind, payload)],
            vec![],
            Some(kind.to_owned()),
            None,
            submitted_at_minute,
        )
    }

    pub fn transfer_possession(
        request_id: RequestId,
        actor_id: ActorId,
        stock_lot_id: StockLotId,
        quantity: u64,
        target_actor_id: ActorId,
        submitted_at_minute: SimMinute,
    ) -> Self {
        Self {
            request_id,
            actor_id,
            desired_effects: vec![DesiredEffect::new(
                "owner_authorized_possession_transfer",
                serde_json::json!({
                    "stock_lot_id": stock_lot_id.as_str(),
                    "quantity": quantity,
                    "target_actor_id": target_actor_id.as_str(),
                }),
            )],
            referenced_entities: vec![stock_lot_id.entity_id(), target_actor_id.entity_id()],
            method_hint: Some("owner_authorized_possession_transfer".to_owned()),
            preconditions_from_actor_view: None,
            submitted_at_minute,
        }
    }
}

/// Terms proposed by a seller for an explicitly accepted exchange.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SaleTerms {
    pub recipient_id: ActorId,
    pub lot_id: StockLotId,
    pub quantity: u64,
    pub payment_lot_id: StockLotId,
    pub payment_quantity: u64,
}

/// A signed timestamp used only for observations and historical facts before T=0.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct HistoricalMinute(i64);

impl HistoricalMinute {
    pub const fn new(value: i64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> i64 {
        self.0
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub id: LocationId,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteRequirement {
    pub object_id: StructureId,
    #[serde(rename = "min_condition")]
    pub minimum_condition: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub id: RouteId,
    pub from: LocationId,
    pub to: LocationId,
    pub bidirectional: bool,
    pub duration_minutes: SimMinute,
    #[serde(rename = "requires")]
    pub requirement: Option<RouteRequirement>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Structure {
    pub id: StructureId,
    pub kind: String,
    pub condition: u16,
    pub max_condition: u16,
    pub spans_route_id: RouteId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Npc,
    Player,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub enum Position {
    AtLocation(LocationId),
    InTransit {
        route_id: RouteId,
        origin: LocationId,
        destination: LocationId,
        departure_minute: SimMinute,
        arrival_minute: SimMinute,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActorMetadata {
    pub role_hint: String,
    pub initial_interest_tags: Vec<String>,
    pub autonomous_decisions: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub id: ActorId,
    pub name: String,
    pub kind: ActorKind,
    pub position: Position,
    pub metadata: ActorMetadata,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StockLot {
    pub id: StockLotId,
    pub resource: ResourceId,
    pub quantity: u64,
    pub holder_id: EntityId,
    pub legal_owner_id: EntityId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairCalibration {
    pub subject_id: StructureId,
    pub stage_count: u16,
    pub checkpoint_minutes: u16,
    pub checkpoints_per_stage: u16,
    pub wood_cost_per_checkpoint: Vec<u64>,
    pub condition_gain_per_checkpoint: u16,
    pub condition_threshold_to_start_next_stage: u16,
    pub max_condition: u16,
    pub work_requires_actor_present: bool,
}

/// Authoritative facts. Fields are private so callers cannot bypass validation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorldState {
    entities: BTreeSet<EntityId>,
    locations: BTreeMap<LocationId, Location>,
    routes: BTreeMap<RouteId, Route>,
    structures: BTreeMap<StructureId, Structure>,
    actors: BTreeMap<ActorId, Actor>,
    stock_lots: BTreeMap<StockLotId, StockLot>,
    repair_calibrations: BTreeMap<StructureId, RepairCalibration>,
}

impl WorldState {
    /// Constructs and validates an objective world from owned component values.
    /// The returned state exposes only immutable public accessors; authoritative mutation remains
    /// private to the simulation engine.
    pub fn from_parts(
        locations: Vec<Location>,
        routes: Vec<Route>,
        structures: Vec<Structure>,
        actors: Vec<Actor>,
        stock_lots: Vec<StockLot>,
    ) -> Result<Self, WorldValidationError> {
        let state = Self {
            entities: BTreeSet::new(),
            repair_calibrations: BTreeMap::new(),
            locations: unique_by_id(locations, |item| item.id.clone())?,
            routes: unique_by_id(routes, |item| item.id.clone())?,
            structures: unique_by_id(structures, |item| item.id.clone())?,
            actors: unique_by_id(actors, |item| item.id.clone())?,
            stock_lots: unique_by_id(stock_lots, |item| item.id.clone())?,
        };
        let mut state = state;
        state
            .entities
            .extend(state.locations.keys().map(LocationId::entity_id));
        state
            .entities
            .extend(state.routes.keys().map(RouteId::entity_id));
        state
            .entities
            .extend(state.structures.keys().map(StructureId::entity_id));
        state
            .entities
            .extend(state.actors.keys().map(ActorId::entity_id));
        state
            .entities
            .extend(state.stock_lots.keys().map(StockLotId::entity_id));
        state.validate()?;
        Ok(state)
    }

    pub fn locations(&self) -> &BTreeMap<LocationId, Location> {
        &self.locations
    }

    pub fn entities(&self) -> &BTreeSet<EntityId> {
        &self.entities
    }

    pub fn routes(&self) -> &BTreeMap<RouteId, Route> {
        &self.routes
    }

    pub fn structures(&self) -> &BTreeMap<StructureId, Structure> {
        &self.structures
    }

    pub fn actors(&self) -> &BTreeMap<ActorId, Actor> {
        &self.actors
    }

    pub fn stock_lots(&self) -> &BTreeMap<StockLotId, StockLot> {
        &self.stock_lots
    }

    pub fn actor(&self, id: &ActorId) -> Option<&Actor> {
        self.actors.get(id)
    }

    pub fn route(&self, id: &RouteId) -> Option<&Route> {
        self.routes.get(id)
    }

    pub fn stock_lot(&self, id: &StockLotId) -> Option<&StockLot> {
        self.stock_lots.get(id)
    }

    pub fn repair_calibration(&self, id: &StructureId) -> Option<&RepairCalibration> {
        self.repair_calibrations.get(id)
    }

    pub(crate) fn install_repair_calibration(
        &mut self,
        calibration: RepairCalibration,
    ) -> Result<(), WorldValidationError> {
        let id = calibration.subject_id.clone();
        if self.repair_calibrations.contains_key(&id)
            || !self.valid_repair_calibration(&id, &calibration)
        {
            return Err(WorldValidationError::InvalidRepairCalibration(id));
        }
        self.repair_calibrations.insert(id, calibration);
        Ok(())
    }

    fn valid_repair_calibration(&self, id: &StructureId, c: &RepairCalibration) -> bool {
        self.structures.get(id).is_some_and(|s| {
            &c.subject_id == id
                && c.stage_count > 0
                && c.checkpoint_minutes > 0
                && c.checkpoints_per_stage > 0
                && c.condition_gain_per_checkpoint > 0
                && c.wood_cost_per_checkpoint.len() == usize::from(c.checkpoints_per_stage)
                && c.max_condition == s.max_condition
                && c.condition_threshold_to_start_next_stage <= c.max_condition
                && self.routes.contains_key(&s.spans_route_id)
        })
    }

    pub(crate) fn replace_structure_condition_for_engine(
        &mut self,
        id: &StructureId,
        condition: u16,
    ) -> Option<u16> {
        let structure = self.structures.get_mut(id)?;
        if condition > structure.max_condition {
            return None;
        }
        Some(std::mem::replace(&mut structure.condition, condition))
    }

    pub(crate) fn structure(&self, id: &StructureId) -> Option<&Structure> {
        self.structures.get(id)
    }

    pub fn structure_condition(&self, id: &StructureId) -> Option<(u16, u16)> {
        self.structures
            .get(id)
            .map(|structure| (structure.condition, structure.max_condition))
    }

    pub fn total_quantity(&self, resource: &ResourceId) -> Option<u64> {
        self.stock_lots
            .values()
            .filter(|lot| &lot.resource == resource)
            .try_fold(0_u64, |total, lot| total.checked_add(lot.quantity))
    }

    pub(crate) fn validate(&self) -> Result<(), WorldValidationError> {
        for (id, calibration) in &self.repair_calibrations {
            if !self.valid_repair_calibration(id, calibration) {
                return Err(WorldValidationError::InvalidRepairCalibration(id.clone()));
            }
        }
        let mut expected_entities = BTreeSet::new();
        let typed_ids = self
            .locations
            .keys()
            .map(LocationId::as_str)
            .chain(self.routes.keys().map(RouteId::as_str))
            .chain(self.structures.keys().map(StructureId::as_str))
            .chain(self.actors.keys().map(ActorId::as_str))
            .chain(self.stock_lots.keys().map(StockLotId::as_str));
        if typed_ids.clone().any(|id| id.trim().is_empty()) {
            return Err(WorldValidationError::EmptyEntityId);
        }
        expected_entities.extend(self.locations.keys().map(LocationId::entity_id));
        expected_entities.extend(self.routes.keys().map(RouteId::entity_id));
        expected_entities.extend(self.structures.keys().map(StructureId::entity_id));
        expected_entities.extend(self.actors.keys().map(ActorId::entity_id));
        expected_entities.extend(self.stock_lots.keys().map(StockLotId::entity_id));
        if expected_entities != self.entities {
            return Err(WorldValidationError::EntityIndexMismatch);
        }
        for route in self.routes.values() {
            if !self.locations.contains_key(&route.from) || !self.locations.contains_key(&route.to)
            {
                return Err(WorldValidationError::MissingRouteLocation(route.id.clone()));
            }
            if route.duration_minutes.value() == 0 {
                return Err(WorldValidationError::ZeroRouteDuration(route.id.clone()));
            }
            if let Some(requirement) = &route.requirement {
                let Some(structure) = self.structures.get(&requirement.object_id) else {
                    return Err(WorldValidationError::MissingRouteStructure(
                        route.id.clone(),
                    ));
                };
                if requirement.minimum_condition > structure.max_condition {
                    return Err(WorldValidationError::InvalidRouteThreshold(
                        route.id.clone(),
                    ));
                }
                if structure.spans_route_id != route.id {
                    return Err(WorldValidationError::RouteStructureMismatch(
                        route.id.clone(),
                    ));
                }
            }
        }
        for structure in self.structures.values() {
            if structure.condition > structure.max_condition {
                return Err(WorldValidationError::InvalidStructureCondition(
                    structure.id.clone(),
                ));
            }
            if !self.routes.contains_key(&structure.spans_route_id) {
                return Err(WorldValidationError::MissingStructureRoute(
                    structure.id.clone(),
                ));
            }
        }
        for actor in self.actors.values() {
            match &actor.position {
                Position::AtLocation(location_id) => {
                    if !self.locations.contains_key(location_id) {
                        return Err(WorldValidationError::MissingActorLocation(actor.id.clone()));
                    }
                }
                Position::InTransit {
                    route_id,
                    origin,
                    destination,
                    departure_minute,
                    arrival_minute,
                } => {
                    let Some(route) = self.routes.get(route_id) else {
                        return Err(WorldValidationError::MissingTransitRoute(actor.id.clone()));
                    };
                    if !route.allows_direction(origin, destination) {
                        return Err(WorldValidationError::InvalidTransitDirection(
                            actor.id.clone(),
                        ));
                    }
                    if departure_minute.checked_add(route.duration_minutes.value())
                        != Some(*arrival_minute)
                        || arrival_minute <= departure_minute
                    {
                        return Err(WorldValidationError::InvalidTransitTiming(actor.id.clone()));
                    }
                }
            }
        }
        for lot in self.stock_lots.values() {
            if !self.entities.contains(&lot.holder_id)
                || !self.entities.contains(&lot.legal_owner_id)
            {
                return Err(WorldValidationError::MissingStockActor(lot.id.clone()));
            }
        }
        Ok(())
    }

    /// M1 only implements stock holding and legal-owner authority attached to actors.
    /// This is a current capability boundary, not a claim that other kinds are impossible.
    pub(crate) fn validate_m1_stock_participants(&self) -> Result<(), WorldValidationError> {
        for lot in self.stock_lots.values() {
            if !self
                .actors
                .contains_key(&ActorId::new(lot.holder_id.as_str()))
            {
                return Err(WorldValidationError::UnsupportedStockHolder(
                    lot.holder_id.clone(),
                ));
            }
            if !self
                .actors
                .contains_key(&ActorId::new(lot.legal_owner_id.as_str()))
            {
                return Err(WorldValidationError::UnsupportedStockOwner(
                    lot.legal_owner_id.clone(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn replace_actor_position_for_engine(
        &mut self,
        id: &ActorId,
        position: Position,
    ) -> Option<Position> {
        let actor = self.actors.get_mut(id)?;
        Some(std::mem::replace(&mut actor.position, position))
    }

    pub(crate) fn replace_stock_lot_for_engine(&mut self, lot: StockLot) -> Option<StockLot> {
        self.stock_lots
            .get_mut(&lot.id)
            .map(|existing| std::mem::replace(existing, lot))
    }

    pub(crate) fn restore_stock_lot_for_engine(
        &mut self,
        id: &StockLotId,
        previous: Option<StockLot>,
    ) {
        match previous {
            Some(lot) => {
                self.stock_lots.insert(id.clone(), lot);
            }
            None => {
                self.stock_lots.remove(id);
                self.entities.remove(&id.entity_id());
            }
        }
    }

    pub(crate) fn insert_stock_lot(&mut self, lot: StockLot) -> Result<(), WorldValidationError> {
        let id = lot.id.clone();
        if self.stock_lots.contains_key(&id) || self.entities.contains(&id.entity_id()) {
            return Err(WorldValidationError::DuplicateStockLot(id));
        }
        if !self.entities.contains(&lot.holder_id) || !self.entities.contains(&lot.legal_owner_id) {
            return Err(WorldValidationError::MissingStockActor(lot.id));
        }
        self.entities.insert(id.entity_id());
        self.stock_lots.insert(id, lot);
        Ok(())
    }

    pub(crate) fn insert_stock_lot_for_engine(
        &mut self,
        lot: StockLot,
    ) -> Result<(), WorldValidationError> {
        self.insert_stock_lot(lot)
    }
}

fn unique_by_id<K: Ord, V>(
    values: Vec<V>,
    id_of: impl Fn(&V) -> K,
) -> Result<BTreeMap<K, V>, WorldValidationError> {
    let mut map = BTreeMap::new();
    for value in values {
        let id = id_of(&value);
        if map.insert(id, value).is_some() {
            return Err(WorldValidationError::DuplicateTypedId);
        }
    }
    Ok(map)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorldValidationError {
    InvalidRepairCalibration(StructureId),
    DuplicateTypedId,
    EmptyEntityId,
    EntityIndexMismatch,
    DuplicateStockLot(StockLotId),
    MissingRouteLocation(RouteId),
    ZeroRouteDuration(RouteId),
    MissingRouteStructure(RouteId),
    InvalidRouteThreshold(RouteId),
    RouteStructureMismatch(RouteId),
    InvalidStructureCondition(StructureId),
    MissingStructureRoute(StructureId),
    MissingActorLocation(ActorId),
    MissingTransitRoute(ActorId),
    InvalidTransitDirection(ActorId),
    InvalidTransitTiming(ActorId),
    MissingStockActor(StockLotId),
    UnsupportedStockHolder(EntityId),
    UnsupportedStockOwner(EntityId),
}

impl Route {
    pub fn allows_direction(&self, origin: &LocationId, destination: &LocationId) -> bool {
        (origin == &self.from && destination == &self.to)
            || (self.bidirectional && origin == &self.to && destination == &self.from)
    }
}
