use super::*;

impl Engine {
    pub(super) fn resolve(
        &mut self,
        proposal: ProposedInteraction,
        journal: &mut AdvanceJournal,
    ) -> Result<OperationResolution, EngineError> {
        if proposal.desired_effects.len() != 1 {
            return Ok(self.unsupported(
                proposal.request_id,
                "no single supported effect was proposed",
            ));
        }
        let effect = &proposal.desired_effects[0];
        match effect.kind.as_str() {
            "begin_travel" | "attempt_travel" => {
                if proposal
                    .method_hint
                    .as_deref()
                    .is_some_and(|method| method != effect.kind)
                {
                    return Ok(
                        self.unsupported(proposal.request_id, "method is not supported for travel")
                    );
                }
                let Ok(payload) = serde_json::from_value::<TravelPayload>(effect.payload.clone())
                else {
                    return Ok(self.rejected(proposal.request_id, "invalid_travel_payload"));
                };
                let attempted = effect.kind == "attempt_travel";
                self.begin_travel(proposal, payload, attempted, journal)
            }
            "observe_structure" | "tell_condition" => {
                if proposal
                    .method_hint
                    .as_deref()
                    .is_some_and(|method| method != effect.kind)
                {
                    return Ok(
                        self.unsupported(proposal.request_id, "unsupported knowledge method")
                    );
                }
                self.knowledge_action(proposal, journal)
            }
            "start_repair" | "grant_consumption" | "revoke_consumption" => {
                if proposal
                    .method_hint
                    .as_deref()
                    .is_some_and(|method| method != effect.kind)
                {
                    return Ok(self.unsupported(proposal.request_id, "unsupported repair method"));
                }
                self.repair_action(proposal, journal)
            }
            "offer_sale" | "offer_gift" | "accept_offer" | "cancel_offer" | "take_possession" => {
                if proposal
                    .method_hint
                    .as_deref()
                    .is_some_and(|method| method != effect.kind)
                {
                    return Ok(self.unsupported(proposal.request_id, "unsupported stock method"));
                }
                self.stock_action(proposal, journal)
            }
            "owner_authorized_possession_transfer" => {
                if proposal
                    .method_hint
                    .as_deref()
                    .is_some_and(|method| method != "owner_authorized_possession_transfer")
                {
                    return Ok(self.unsupported(
                        proposal.request_id,
                        "method is not supported for this transfer",
                    ));
                }
                let Ok(payload) = serde_json::from_value::<TransferPayload>(effect.payload.clone())
                else {
                    return Ok(self.rejected(proposal.request_id, "invalid_transfer_payload"));
                };
                self.transfer_possession(proposal, payload, journal)
            }
            _ => Ok(self.unsupported(proposal.request_id, "no applicable M1 interaction model")),
        }
    }

    fn begin_travel(
        &mut self,
        proposal: ProposedInteraction,
        payload: TravelPayload,
        attempted: bool,
        journal: &mut AdvanceJournal,
    ) -> Result<OperationResolution, EngineError> {
        let Some(actor) = self.world.actor(&proposal.actor_id) else {
            return Ok(self.rejected(proposal.request_id, "actor_not_found"));
        };
        let origin = match &actor.position {
            Position::AtLocation(origin) => origin.clone(),
            Position::InTransit { .. } => {
                return Ok(self.rejected(proposal.request_id, "actor_not_at_a_location"));
            }
        };
        let Some(route) = self.world.route(&payload.route_id) else {
            return Ok(self.rejected(proposal.request_id, "route_not_found"));
        };
        let destination = if route.from == origin {
            route.to.clone()
        } else if route.bidirectional && route.to == origin {
            route.from.clone()
        } else {
            return Ok(self.rejected(proposal.request_id, "route_does_not_start_here"));
        };
        if let Some(requirement) = &route.requirement {
            let Some((condition, _)) = self.world.structure_condition(&requirement.object_id)
            else {
                return Ok(self.rejected(proposal.request_id, "route_unavailable"));
            };
            if condition < requirement.minimum_condition {
                if !attempted {
                    return Ok(self.rejected(proposal.request_id, "route_unavailable"));
                }
                let request_id = proposal.request_id.clone();
                return match self.commit_validated_change(
                    ValidatedChange::TravelBlocked {
                        request_id: request_id.clone(),
                        actor_id: proposal.actor_id,
                        route_id: route.id.clone(),
                        obstacle_id: requirement.object_id.clone(),
                    },
                    journal,
                ) {
                    Ok(event_ids) => Ok(OperationResolution {
                        request_id,
                        disposition: Disposition::AttemptFailed,
                        event_ids,
                        actor_feedback: "The route is blocked here.".to_owned(),
                        diagnostic_cause: Some("route_unavailable".to_owned()),
                    }),
                    Err(ChangeError::Rejected(cause)) => Ok(self.rejected(request_id, cause)),
                    Err(ChangeError::Fatal(error)) => Err(error),
                };
            }
        }
        let Some(arrival_minute) = self.now.checked_add(route.duration_minutes.value()) else {
            return Ok(self.rejected(proposal.request_id, "travel_time_overflow"));
        };
        let request_id = proposal.request_id.clone();
        match self.commit_validated_change(
            ValidatedChange::BeginTravel {
                request_id: request_id.clone(),
                actor_id: proposal.actor_id,
                route_id: route.id.clone(),
                origin,
                destination,
                departure_minute: self.now,
                arrival_minute,
            },
            journal,
        ) {
            Ok(events) => Ok(OperationResolution {
                request_id,
                disposition: Disposition::Succeeded,
                event_ids: events,
                actor_feedback: "Travel began.".to_owned(),
                diagnostic_cause: None,
            }),
            Err(ChangeError::Rejected(cause)) => Ok(self.rejected(request_id, cause)),
            Err(ChangeError::Fatal(error)) => Err(error),
        }
    }

    fn transfer_possession(
        &mut self,
        proposal: ProposedInteraction,
        payload: TransferPayload,
        journal: &mut AdvanceJournal,
    ) -> Result<OperationResolution, EngineError> {
        if payload.quantity == 0 {
            return Ok(self.rejected(proposal.request_id, "transfer_quantity_must_be_positive"));
        }
        let Some(source) = self.world.actor(&proposal.actor_id) else {
            return Ok(self.rejected(proposal.request_id, "actor_not_found"));
        };
        let Position::AtLocation(source_location) = &source.position else {
            return Ok(self.rejected(proposal.request_id, "source_not_at_a_location"));
        };
        let Some(target) = self.world.actor(&payload.target_actor_id) else {
            return Ok(self.rejected(proposal.request_id, "recipient_not_found"));
        };
        let Position::AtLocation(target_location) = &target.position else {
            return Ok(self.rejected(proposal.request_id, "recipient_not_at_a_location"));
        };
        if source_location != target_location || proposal.actor_id == payload.target_actor_id {
            return Ok(self.rejected(proposal.request_id, "recipient_not_co_located"));
        }
        let Some(lot) = self.world.stock_lot(&payload.stock_lot_id) else {
            return Ok(self.rejected(proposal.request_id, "stock_lot_not_found"));
        };
        let source_entity = proposal.actor_id.entity_id();
        if lot.holder_id != source_entity || lot.legal_owner_id != source_entity {
            return Ok(self.rejected(proposal.request_id, "source_cannot_authorize_transfer"));
        }
        if payload.quantity > lot.quantity {
            return Ok(self.rejected(proposal.request_id, "insufficient_stock"));
        }

        let source_lot_id = lot.id.clone();
        let is_partial = payload.quantity < lot.quantity;
        let (transferred_lot_id, next_allocator) = if is_partial {
            let Some((id, next)) = self.next_lot_id_candidate() else {
                return Ok(self.rejected(proposal.request_id, "stock_id_allocator_exhausted"));
            };
            (Some(id), Some(next))
        } else {
            (None, None)
        };
        let request_id = proposal.request_id.clone();
        match self.commit_validated_change(
            ValidatedChange::TransferPossession {
                request_id: request_id.clone(),
                actor_id: proposal.actor_id,
                stock_lot_id: source_lot_id,
                quantity: payload.quantity,
                target_actor_id: payload.target_actor_id,
                transferred_lot_id,
                next_lot_allocator: next_allocator,
            },
            journal,
        ) {
            Ok(events) => Ok(OperationResolution {
                request_id,
                disposition: Disposition::Succeeded,
                event_ids: events,
                actor_feedback: "Possession was transferred.".to_owned(),
                diagnostic_cause: None,
            }),
            Err(ChangeError::Rejected(cause)) => Ok(self.rejected(request_id, cause)),
            Err(ChangeError::Fatal(error)) => Err(error),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TravelPayload {
    pub(super) route_id: RouteId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TransferPayload {
    pub(super) stock_lot_id: StockLotId,
    pub(super) quantity: u64,
    pub(super) target_actor_id: ActorId,
}
