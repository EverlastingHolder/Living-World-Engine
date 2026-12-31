use super::*;
use crate::model::{ActorId, SaleTerms};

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

type OpenOffer = (ActorId, Gift, Option<(StockLotId, u64)>);

pub(super) struct PreparedTransfer {
    source: StockLot,
    moved: StockLot,
    remainder: Option<StockLot>,
    next_allocator: u64,
}

pub(super) struct PreparedStock {
    pub(super) event: WorldEvent,
    transfers: Vec<PreparedTransfer>,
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
        self.prepare_transfer_from(
            lot_id,
            quantity,
            holder,
            recipient,
            owner,
            self.next_generated_lot_id,
        )
    }

    fn prepare_transfer_from(
        &self,
        lot_id: &StockLotId,
        quantity: u64,
        holder: &ActorId,
        recipient: &ActorId,
        owner: Option<&ActorId>,
        cursor: u64,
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
        let mut next_allocator = cursor;
        if quantity < source.quantity {
            let Some((id, next)) = self.lot_id_candidate_from(cursor) else {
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

    pub(super) fn lot_id_candidate_from(&self, mut cursor: u64) -> Option<(StockLotId, u64)> {
        loop {
            let next = cursor.checked_add(1)?;
            let id = StockLotId::new(format!("LOT_M1_{cursor:016X}"));
            if !self.world.entities().contains(&id.entity_id()) {
                return Some((id, next));
            }
            cursor = next;
        }
    }

    fn open_offer(&self, id: &RequestId) -> Result<OpenOffer, &'static str> {
        let mut offer = None;
        for event in &self.events {
            match &event.kind {
                WorldEventKind::GiftOffered {
                    recipient_id,
                    lot_id,
                    quantity,
                } if event.request_id.as_ref() == Some(id) => {
                    let giver = event.actor_id.clone().ok_or("invalid_offer")?;
                    offer = Some((
                        giver,
                        Gift {
                            recipient_id: recipient_id.clone(),
                            lot_id: lot_id.clone(),
                            quantity: *quantity,
                        },
                        None,
                    ));
                }
                WorldEventKind::SaleOffered { terms } if event.request_id.as_ref() == Some(id) => {
                    let giver = event.actor_id.clone().ok_or("invalid_offer")?;
                    offer = Some((
                        giver,
                        Gift {
                            recipient_id: terms.recipient_id.clone(),
                            lot_id: terms.lot_id.clone(),
                            quantity: terms.quantity,
                        },
                        Some((terms.payment_lot_id.clone(), terms.payment_quantity)),
                    ));
                }
                WorldEventKind::OfferCanceled { offer_id }
                | WorldEventKind::GiftAccepted { offer_id, .. }
                | WorldEventKind::SaleAccepted { offer_id, .. }
                    if offer_id == id =>
                {
                    return Err("offer_closed");
                }
                _ => {}
            }
        }
        offer.ok_or("offer_not_found")
    }

    fn validate_sale(&self, seller: &ActorId, terms: &SaleTerms) -> Result<(), &'static str> {
        if terms.lot_id == terms.payment_lot_id {
            return Err("overlapping_legs");
        }
        self.colocated(seller, &terms.recipient_id)?;
        for (id, quantity, owner) in [
            (&terms.lot_id, terms.quantity, seller),
            (
                &terms.payment_lot_id,
                terms.payment_quantity,
                &terms.recipient_id,
            ),
        ] {
            let lot = self.world.stock_lot(id).ok_or("stock_lot_not_found")?;
            if lot.holder_id != owner.entity_id()
                || lot.legal_owner_id != owner.entity_id()
                || quantity == 0
                || quantity > lot.quantity
            {
                return Err("invalid_sale");
            }
        }
        Ok(())
    }

    pub(super) fn prepare_stock(
        &self,
        proposal: ProposedInteraction,
    ) -> Result<PreparedStock, &'static str> {
        let actor = &proposal.actor_id;
        let effect = &proposal.desired_effects[0];
        let mut transfers = Vec::new();
        let kind = match effect.kind.as_str() {
            "offer_sale" => {
                let terms: SaleTerms =
                    serde_json::from_value(effect.payload.clone()).map_err(|_| "invalid_sale")?;
                self.validate_sale(actor, &terms)?;
                WorldEventKind::SaleOffered { terms }
            }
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
                let (giver, gift, payment) = self.open_offer(&p.offer_id)?;
                let recipient = gift.recipient_id;
                let lot_id = gift.lot_id;
                let quantity = gift.quantity;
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
                    if let Some((payment_lot, payment_quantity)) = payment {
                        let terms = SaleTerms {
                            recipient_id: recipient.clone(),
                            lot_id: lot_id.clone(),
                            quantity,
                            payment_lot_id: payment_lot.clone(),
                            payment_quantity,
                        };
                        self.validate_sale(&giver, &terms)?;
                        let goods = self.prepare_transfer(
                            &lot_id,
                            quantity,
                            &giver,
                            &recipient,
                            Some(&recipient),
                        )?;
                        let funds = self.prepare_transfer_from(
                            &payment_lot,
                            payment_quantity,
                            &recipient,
                            &giver,
                            Some(&giver),
                            goods.next_allocator,
                        )?;
                        let goods_lot_id = goods.remainder.as_ref().map(|_| goods.moved.id.clone());
                        let payment_lot_id =
                            funds.remainder.as_ref().map(|_| funds.moved.id.clone());
                        transfers.push(goods);
                        transfers.push(funds);
                        WorldEventKind::SaleAccepted {
                            offer_id: p.offer_id,
                            goods_lot_id,
                            payment_lot_id,
                        }
                    } else {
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
                        transfers.push(prepared);
                        WorldEventKind::GiftAccepted {
                            offer_id: p.offer_id,
                            lot_id,
                            transferred_lot_id,
                            quantity,
                            recipient_id: recipient,
                        }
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
                transfers.push(prepared);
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
            transfers,
            next_sequence,
        })
    }

    pub(super) fn apply_stock(
        &mut self,
        prepared: PreparedStock,
        journal: &mut AdvanceJournal,
    ) -> Result<WorldEvent, EngineError> {
        for transfer in prepared.transfers {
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
