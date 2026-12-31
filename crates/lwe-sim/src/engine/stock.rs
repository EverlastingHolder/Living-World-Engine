use super::*;
use crate::model::ActorId;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Gift {
    recipient_id: ActorId,
    lot_id: StockLotId,
    quantity: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    offer_id: RequestId,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    holder_id: ActorId,
    lot_id: StockLotId,
    quantity: u64,
}

pub(super) struct PreparedTransfer {
    source: StockLot,
    moved: StockLot,
    remainder: Option<StockLot>,
    next_allocator: u64,
}

pub(super) struct PreparedStock {
    pub(super) event: WorldEvent,
    transfer: Option<PreparedTransfer>,
    next_sequence: u64,
}

impl Engine {
    fn colocated(&self, a: &ActorId, b: &ActorId) -> Result<(), &'static str> {
        if a == b {
            return Err("same_actor");
        }
        let Some(a) = self.world.actor(a) else {
            return Err("actor_not_found");
        };
        let Some(b) = self.world.actor(b) else {
            return Err("actor_not_found");
        };
        if !matches!((&a.position, &b.position), (Position::AtLocation(x), Position::AtLocation(y)) if x == y)
        {
            return Err("actors_not_co_located");
        }
        Ok(())
    }

    pub(super) fn prepare_transfer(
        &self,
        lot_id: &StockLotId,
        quantity: u64,
        holder: &ActorId,
        recipient: &ActorId,
        owner: Option<&ActorId>,
    ) -> Result<PreparedTransfer, &'static str> {
        self.colocated(holder, recipient)?;
        let Some(source) = self.world.stock_lot(lot_id).cloned() else {
            return Err("stock_lot_not_found");
        };
        if source.holder_id != holder.entity_id() {
            return Err("holder_changed");
        }
        if quantity == 0 || quantity > source.quantity {
            return Err("invalid_quantity");
        }
        let mut moved = source.clone();
        let mut remainder = None;
        let mut next_allocator = self.next_generated_lot_id;
        if quantity < source.quantity {
            let Some((id, next)) = self.next_lot_id_candidate() else {
                return Err("stock_id_allocator_exhausted");
            };
            moved.id = id;
            moved.quantity = quantity;
            let mut rest = source.clone();
            rest.quantity -= quantity;
            remainder = Some(rest);
            next_allocator = next;
        }
        moved.holder_id = recipient.entity_id();
        if let Some(owner) = owner {
            moved.legal_owner_id = owner.entity_id();
        }
        Ok(PreparedTransfer {
            source,
            moved,
            remainder,
            next_allocator,
        })
    }

    pub(super) fn apply_transfer(
        &mut self,
        transfer: PreparedTransfer,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
        let PreparedTransfer {
            source,
            moved,
            remainder,
            next_allocator,
        } = transfer;
        if let Some(rest) = remainder {
            let previous = self
                .world
                .replace_stock_lot_for_engine(rest)
                .ok_or(EngineError::TransactionInvariantViolation)?;
            journal.undo.push(EngineUndo::StockLot {
                lot_id: source.id,
                previous: Some(previous),
            });
            let id = moved.id.clone();
            self.world
                .insert_stock_lot_for_engine(moved)
                .map_err(|_| EngineError::TransactionInvariantViolation)?;
            journal.undo.push(EngineUndo::StockLot {
                lot_id: id,
                previous: None,
            });
        } else {
            let id = moved.id.clone();
            let previous = self
                .world
                .replace_stock_lot_for_engine(moved)
                .ok_or(EngineError::TransactionInvariantViolation)?;
            journal.undo.push(EngineUndo::StockLot {
                lot_id: id,
                previous: Some(previous),
            });
        }
        self.next_generated_lot_id = next_allocator;
        Ok(())
    }

    fn open_gift(
        &self,
        id: &RequestId,
    ) -> Result<(ActorId, ActorId, StockLotId, u64), &'static str> {
        let mut gift = None;
        for event in &self.events {
            match &event.kind {
                WorldEventKind::GiftOffered {
                    recipient_id,
                    lot_id,
                    quantity,
                } if event.request_id.as_ref() == Some(id) => {
                    let Some(giver) = event.actor_id.clone() else {
                        return Err("invalid_offer");
                    };
                    gift = Some((giver, recipient_id.clone(), lot_id.clone(), *quantity));
                }
                WorldEventKind::OfferCanceled { offer_id }
                | WorldEventKind::GiftAccepted { offer_id, .. }
                    if offer_id == id =>
                {
                    return Err("offer_closed");
                }
                _ => {}
            }
        }
        gift.ok_or("offer_not_found")
    }

    pub(super) fn prepare_stock(
        &self,
        proposal: ProposedInteraction,
    ) -> Result<PreparedStock, &'static str> {
        let actor = &proposal.actor_id;
        let effect = &proposal.desired_effects[0];
        let mut transfer = None;
        let kind = match effect.kind.as_str() {
            "offer_gift" => {
                let p: Gift =
                    serde_json::from_value(effect.payload.clone()).map_err(|_| "invalid_gift")?;
                self.colocated(actor, &p.recipient_id)?;
                let Some(lot) = self.world.stock_lot(&p.lot_id) else {
                    return Err("stock_lot_not_found");
                };
                if lot.holder_id != actor.entity_id()
                    || lot.legal_owner_id != actor.entity_id()
                    || p.quantity == 0
                    || p.quantity > lot.quantity
                {
                    return Err("invalid_gift");
                }
                WorldEventKind::GiftOffered {
                    recipient_id: p.recipient_id,
                    lot_id: p.lot_id,
                    quantity: p.quantity,
                }
            }
            "accept_offer" | "cancel_offer" => {
                let p: Offer =
                    serde_json::from_value(effect.payload.clone()).map_err(|_| "invalid_offer")?;
                let (giver, recipient, lot_id, quantity) = self.open_gift(&p.offer_id)?;
                if effect.kind == "cancel_offer" {
                    if actor != &giver && actor != &recipient {
                        return Err("not_offer_party");
                    }
                    WorldEventKind::OfferCanceled {
                        offer_id: p.offer_id,
                    }
                } else {
                    if actor != &recipient {
                        return Err("not_recipient");
                    }
                    let Some(lot) = self.world.stock_lot(&lot_id) else {
                        return Err("stock_lot_not_found");
                    };
                    if lot.legal_owner_id != giver.entity_id() {
                        return Err("owner_changed");
                    }
                    let prepared = self.prepare_transfer(
                        &lot_id,
                        quantity,
                        &giver,
                        &recipient,
                        Some(&recipient),
                    )?;
                    let transferred_lot_id = prepared
                        .remainder
                        .as_ref()
                        .map(|_| prepared.moved.id.clone());
                    transfer = Some(prepared);
                    WorldEventKind::GiftAccepted {
                        offer_id: p.offer_id,
                        lot_id,
                        transferred_lot_id,
                        quantity,
                        recipient_id: recipient,
                    }
                }
            }
            "take_possession" => {
                let p: Take =
                    serde_json::from_value(effect.payload.clone()).map_err(|_| "invalid_take")?;
                let prepared =
                    self.prepare_transfer(&p.lot_id, p.quantity, &p.holder_id, actor, None)?;
                let transferred_lot_id = prepared
                    .remainder
                    .as_ref()
                    .map(|_| prepared.moved.id.clone());
                transfer = Some(prepared);
                WorldEventKind::PossessionTaken {
                    lot_id: p.lot_id,
                    transferred_lot_id,
                    quantity: p.quantity,
                    holder_id: p.holder_id,
                }
            }
            _ => return Err("unsupported_stock_action"),
        };
        let next_sequence = self
            .next_event_sequence
            .checked_add(1)
            .ok_or("event_id_sequence_exhausted")?;
        Ok(PreparedStock {
            event: WorldEvent {
                id: EventId::new(self.next_event_sequence),
                at_minute: self.now,
                origin: CausalOrigin::ActorAction,
                actor_id: Some(proposal.actor_id),
                request_id: Some(proposal.request_id),
                parent_event_ids: vec![],
                kind,
            },
            transfer,
            next_sequence,
        })
    }

    pub(super) fn apply_stock(
        &mut self,
        prepared: PreparedStock,
        journal: &mut AdvanceJournal,
    ) -> Result<WorldEvent, EngineError> {
        if let Some(transfer) = prepared.transfer {
            self.apply_transfer(transfer, journal)?;
        }
        self.next_event_sequence = prepared.next_sequence;
        Ok(prepared.event)
    }

    pub(super) fn stock_action(
        &mut self,
        proposal: ProposedInteraction,
        journal: &mut AdvanceJournal,
    ) -> Result<OperationResolution, EngineError> {
        let request_id = proposal.request_id.clone();
        match self.commit_validated_change(ValidatedChange::StockAction(proposal), journal) {
            Ok(event_ids) => Ok(OperationResolution {
                request_id,
                disposition: Disposition::Succeeded,
                event_ids,
                actor_feedback: "Stock action completed.".to_owned(),
                diagnostic_cause: None,
            }),
            Err(ChangeError::Rejected(cause)) => Ok(self.rejected(request_id, cause)),
            Err(ChangeError::Fatal(error)) => Err(error),
        }
    }
}
