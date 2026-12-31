use super::*;
use crate::model::{ResourceId, StructureId};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum RepairStatus {
    Scheduled,
    Interrupted,
    Completed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairWork {
    pub status: RepairStatus,
    pub generation: u64,
    pub completed_checkpoints: u16,
    pub request_id: RequestId,
    worker: ActorId,
    stage: u16,
    condition: u16,
    plan: Vec<Vec<(StockLotId, u64)>>,
    start_event: EventId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConsumptionGrant {
    owner: ActorId,
    holder: ActorId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    structure_id: StructureId,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Permission {
    holder_id: ActorId,
    lot_id: StockLotId,
}

// A stage needs a start, each checkpoint and a completion event. Its first
// checkpoint is scheduled now and the rest are scheduled as they are reached.
fn stage_capacity(
    now: SimMinute,
    remaining: u16,
    minutes: u16,
    event_sequence: u64,
    queue_sequence: u64,
) -> Option<SimMinute> {
    let count = u64::from(remaining);
    if count == 0 {
        return None;
    }
    let duration = u64::from(minutes).checked_mul(count)?;
    now.checked_add(duration)?;
    event_sequence.checked_add(count.checked_add(2)?)?;
    queue_sequence.checked_add(count)?;
    now.checked_add(u64::from(minutes))
}

impl Engine {
    pub fn repair(&self, id: &StructureId) -> Option<&RepairWork> {
        self.repairs.get(id)
    }

    pub(super) fn emit_event(
        &mut self,
        kind: WorldEventKind,
        actor: Option<ActorId>,
        request: Option<RequestId>,
        parents: Vec<EventId>,
        journal: &mut AdvanceJournal,
    ) -> Result<EventId, EngineError> {
        let id = EventId::new(self.next_event_sequence);
        self.next_event_sequence = self
            .next_event_sequence
            .checked_add(1)
            .ok_or(EngineError::TransactionInvariantViolation)?;
        let origin = if actor.is_some() {
            CausalOrigin::ActorAction
        } else {
            CausalOrigin::PhysicalProcess
        };
        self.append_event(
            WorldEvent {
                id,
                at_minute: self.now,
                origin,
                actor_id: actor,
                request_id: request,
                parent_event_ids: parents,
                kind,
            },
            journal,
        );
        Ok(id)
    }

    pub(super) fn at_structure(&self, actor: &ActorId, id: &StructureId) -> bool {
        let Some(structure) = self.world.structure(id) else {
            return false;
        };
        let Some(route) = self.world.route(&structure.spans_route_id) else {
            return false;
        };
        matches!(self.world.actor(actor).map(|a| &a.position), Some(Position::AtLocation(location)) if location == &route.from || location == &route.to)
    }

    fn may_consume(&self, lot: &StockLot, actor: &ActorId) -> bool {
        lot.holder_id == actor.entity_id()
            && (lot.legal_owner_id == actor.entity_id()
                || self.consumption_grants.get(&lot.id).is_some_and(|grant| {
                    grant.holder == *actor && grant.owner.entity_id() == lot.legal_owner_id
                }))
    }

    fn repair_plan(&self, actor: &ActorId, costs: &[u64]) -> Option<Vec<Vec<(StockLotId, u64)>>> {
        let mut available: Vec<_> = self
            .world
            .stock_lots()
            .values()
            .filter(|lot| lot.resource == ResourceId::new("wood") && self.may_consume(lot, actor))
            .map(|lot| (lot.id.clone(), lot.quantity))
            .collect();
        let mut plan = Vec::new();
        for cost in costs {
            let mut needed = *cost;
            let mut checkpoint = Vec::new();
            for (id, quantity) in &mut available {
                let take = needed.min(*quantity);
                if take > 0 {
                    checkpoint.push((id.clone(), take));
                    *quantity -= take;
                    needed -= take;
                }
                if needed == 0 {
                    break;
                }
            }
            if needed != 0 {
                return None;
            }
            plan.push(checkpoint);
        }
        Some(plan)
    }

    fn repair_valid(&self, id: &StructureId, work: &RepairWork) -> bool {
        if !self.at_structure(&work.worker, id)
            || self.world.structure_condition(id).map(|p| p.0) != Some(work.condition)
        {
            return false;
        }
        let mut needed = BTreeMap::<StockLotId, u64>::new();
        for checkpoint in work
            .plan
            .iter()
            .skip(usize::from(work.completed_checkpoints))
        {
            for (lot, quantity) in checkpoint {
                let entry = needed.entry(lot.clone()).or_default();
                let Some(sum) = entry.checked_add(*quantity) else {
                    return false;
                };
                *entry = sum;
            }
        }
        needed.iter().all(|(id, quantity)| {
            self.world.stock_lot(id).is_some_and(|lot| {
                lot.resource == ResourceId::new("wood")
                    && lot.quantity >= *quantity
                    && self.may_consume(lot, &work.worker)
            })
        })
    }

    pub(super) fn repair_action(
        &mut self,
        proposal: ProposedInteraction,
        journal: &mut AdvanceJournal,
    ) -> Result<OperationResolution, EngineError> {
        let request_id = proposal.request_id.clone();
        let effect = &proposal.desired_effects[0];
        let result = if effect.kind == "start_repair" {
            let Ok(p) = serde_json::from_value::<Start>(effect.payload.clone()) else {
                return Ok(self.rejected(request_id, "invalid_repair"));
            };
            self.start_repair(&p.structure_id, &proposal.actor_id, &request_id, journal)
        } else {
            let Ok(p) = serde_json::from_value::<Permission>(effect.payload.clone()) else {
                return Ok(self.rejected(request_id, "invalid_permission"));
            };
            self.change_permission(
                &proposal.actor_id,
                p,
                effect.kind == "grant_consumption",
                &request_id,
                journal,
            )
        };
        match result {
            Ok(id) => Ok(OperationResolution {
                request_id,
                disposition: Disposition::Succeeded,
                event_ids: vec![id],
                actor_feedback: "Action accepted.".to_owned(),
                diagnostic_cause: None,
            }),
            Err(ChangeError::Rejected(cause)) => Ok(self.rejected(request_id, cause)),
            Err(ChangeError::Fatal(error)) => Err(error),
        }
    }

    fn start_repair(
        &mut self,
        id: &StructureId,
        actor: &ActorId,
        request: &RequestId,
        journal: &mut AdvanceJournal,
    ) -> Result<EventId, ChangeError> {
        if !self.at_structure(actor, id) {
            return Err(ChangeError::Rejected("work_site_unavailable"));
        }
        let Some(calibration) = self.world.repair_calibration(id) else {
            return Err(ChangeError::Rejected("no_repair_model"));
        };
        if self
            .repairs
            .values()
            .any(|w| w.status == RepairStatus::Scheduled && w.worker == *actor)
        {
            return Err(ChangeError::Rejected("worker_busy"));
        }
        let (stage, completed, generation) = match self.repairs.get(id) {
            Some(w) if w.status == RepairStatus::Scheduled => {
                return Err(ChangeError::Rejected("structure_busy"));
            }
            Some(w) => {
                let stage = if w.status == RepairStatus::Completed {
                    w.stage
                        .checked_add(1)
                        .ok_or(ChangeError::Rejected("stage_exhausted"))?
                } else {
                    w.stage
                };
                let completed = if w.status == RepairStatus::Completed {
                    0
                } else {
                    w.completed_checkpoints
                };
                (
                    stage,
                    completed,
                    w.generation
                        .checked_add(1)
                        .ok_or(ChangeError::Rejected("generation_exhausted"))?,
                )
            }
            None => (0, 0, 1),
        };
        let condition = self
            .world
            .structure_condition(id)
            .ok_or(ChangeError::Rejected("structure_missing"))?
            .0;
        if stage >= calibration.stage_count
            || (stage > 0 && condition < calibration.condition_threshold_to_start_next_stage)
            || condition >= calibration.max_condition
        {
            return Err(ChangeError::Rejected("stage_unavailable"));
        }
        let remaining = calibration
            .checkpoints_per_stage
            .checked_sub(completed)
            .ok_or(ChangeError::Rejected("invalid_progress"))?;
        if condition
            .checked_add(
                calibration
                    .condition_gain_per_checkpoint
                    .checked_mul(remaining)
                    .ok_or(ChangeError::Rejected("condition_overflow"))?,
            )
            .is_none_or(|v| v > calibration.max_condition)
        {
            return Err(ChangeError::Rejected("condition_overflow"));
        }
        let costs = calibration.wood_cost_per_checkpoint.clone();
        let plan = self
            .repair_plan(actor, &costs[usize::from(completed)..])
            .ok_or(ChangeError::Rejected("insufficient_wood"))?;
        let mut full_plan = vec![vec![]; usize::from(completed)];
        full_plan.extend(plan);
        let due = stage_capacity(
            self.now,
            remaining,
            calibration.checkpoint_minutes,
            self.next_event_sequence,
            self.scheduled.next_sequence().value(),
        )
        .ok_or(ChangeError::Rejected("stage_capacity_exhausted"))?;
        self.scheduled
            .schedule_logged(
                self.now,
                due,
                EngineTask::RepairCheckpoint {
                    structure_id: id.clone(),
                    generation,
                },
                &mut journal.scheduler,
            )
            .map_err(|e| ChangeError::Fatal(EngineError::Schedule(e)))?;
        let event = self
            .emit_event(
                WorldEventKind::RepairStarted {
                    structure_id: id.clone(),
                    generation,
                },
                Some(actor.clone()),
                Some(request.clone()),
                vec![],
                journal,
            )
            .map_err(ChangeError::Fatal)?;
        self.repairs.insert(
            id.clone(),
            RepairWork {
                status: RepairStatus::Scheduled,
                generation,
                completed_checkpoints: completed,
                request_id: request.clone(),
                worker: actor.clone(),
                stage,
                condition,
                plan: full_plan,
                start_event: event,
            },
        );
        Ok(event)
    }

    fn change_permission(
        &mut self,
        actor: &ActorId,
        p: Permission,
        grant: bool,
        request: &RequestId,
        journal: &mut AdvanceJournal,
    ) -> Result<EventId, ChangeError> {
        let Some(lot) = self.world.stock_lot(&p.lot_id) else {
            return Err(ChangeError::Rejected("stock_lot_not_found"));
        };
        if actor == &p.holder_id
            || lot.legal_owner_id != actor.entity_id()
            || lot.holder_id != p.holder_id.entity_id()
            || self.world.actor(actor).is_none()
            || self.world.actor(&p.holder_id).is_none()
        {
            return Err(ChangeError::Rejected("invalid_permission"));
        }
        if grant {
            self.consumption_grants.insert(
                p.lot_id.clone(),
                ConsumptionGrant {
                    owner: actor.clone(),
                    holder: p.holder_id.clone(),
                },
            );
        } else if self.consumption_grants.remove(&p.lot_id).is_none() {
            return Err(ChangeError::Rejected("permission_missing"));
        }
        let kind = if grant {
            WorldEventKind::ConsumptionGranted {
                holder_id: p.holder_id,
                lot_id: p.lot_id,
            }
        } else {
            WorldEventKind::ConsumptionRevoked {
                holder_id: p.holder_id,
                lot_id: p.lot_id,
            }
        };
        self.emit_event(
            kind,
            Some(actor.clone()),
            Some(request.clone()),
            vec![],
            journal,
        )
        .map_err(ChangeError::Fatal)
    }

    pub(super) fn finish_scheduled_request(
        &mut self,
        request: &RequestId,
        disposition: Disposition,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
        let record = self
            .request_ledger
            .get_mut(request)
            .ok_or(EngineError::CorruptRequestLedger)?;
        journal.undo.push(EngineUndo::RequestStatus {
            request_id: request.clone(),
            previous: record.status.clone(),
        });
        let RequestStatus::Scheduled(mut resolution) = record.status.clone() else {
            return Err(EngineError::CorruptRequestLedger);
        };
        resolution.disposition = disposition;
        record.status = RequestStatus::Resolved(resolution);
        Ok(())
    }

    pub(super) fn interrupt_invalid_repairs(
        &mut self,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
        self.consumption_grants.retain(|id, grant| {
            self.world.stock_lot(id).is_some_and(|lot| {
                lot.holder_id == grant.holder.entity_id()
                    && lot.legal_owner_id == grant.owner.entity_id()
            })
        });
        let invalid: Vec<_> = self
            .repairs
            .iter()
            .filter(|(id, w)| w.status == RepairStatus::Scheduled && !self.repair_valid(id, w))
            .map(|(id, w)| (id.clone(), w.clone()))
            .collect();
        for (id, work) in invalid {
            self.emit_event(
                WorldEventKind::RepairInterrupted {
                    structure_id: id.clone(),
                    generation: work.generation,
                },
                None,
                None,
                vec![work.start_event],
                journal,
            )?;
            if let Some(current) = self.repairs.get_mut(&id) {
                current.status = RepairStatus::Interrupted;
            }
            self.finish_scheduled_request(&work.request_id, Disposition::Interrupted, journal)?;
        }
        Ok(())
    }

    pub(super) fn repair_checkpoint(
        &mut self,
        id: StructureId,
        generation: u64,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
        let Some(work) = self.repairs.get(&id).cloned() else {
            return Ok(());
        };
        if work.generation != generation || work.status != RepairStatus::Scheduled {
            return Ok(());
        }
        if !self.repair_valid(&id, &work) {
            return self.interrupt_invalid_repairs(journal);
        }
        let calibration = self
            .world
            .repair_calibration(&id)
            .cloned()
            .ok_or(EngineError::TransactionInvariantViolation)?;
        let checkpoint = usize::from(work.completed_checkpoints);
        let costs = work
            .plan
            .get(checkpoint)
            .ok_or(EngineError::TransactionInvariantViolation)?;
        for (lot_id, quantity) in costs {
            let mut lot = self
                .world
                .stock_lot(lot_id)
                .cloned()
                .ok_or(EngineError::TransactionInvariantViolation)?;
            lot.quantity = lot
                .quantity
                .checked_sub(*quantity)
                .ok_or(EngineError::TransactionInvariantViolation)?;
            let previous = self
                .world
                .replace_stock_lot_for_engine(lot)
                .ok_or(EngineError::TransactionInvariantViolation)?;
            journal.undo.push(EngineUndo::StockLot {
                lot_id: lot_id.clone(),
                previous: Some(previous),
            });
        }
        let condition = work
            .condition
            .checked_add(calibration.condition_gain_per_checkpoint)
            .ok_or(EngineError::TransactionInvariantViolation)?;
        let previous = self
            .world
            .replace_structure_condition_for_engine(&id, condition)
            .ok_or(EngineError::TransactionInvariantViolation)?;
        journal.undo.push(EngineUndo::StructureCondition {
            id: id.clone(),
            previous,
        });
        let completed = work.completed_checkpoints + 1;
        self.emit_event(
            WorldEventKind::RepairCheckpoint {
                structure_id: id.clone(),
                generation,
                checkpoint: completed,
            },
            None,
            None,
            vec![work.start_event],
            journal,
        )?;
        let current = self
            .repairs
            .get_mut(&id)
            .ok_or(EngineError::TransactionInvariantViolation)?;
        current.condition = condition;
        current.completed_checkpoints = completed;
        if completed == calibration.checkpoints_per_stage {
            current.status = RepairStatus::Completed;
            self.emit_event(
                WorldEventKind::RepairStageCompleted {
                    structure_id: id,
                    generation,
                },
                None,
                None,
                vec![work.start_event],
                journal,
            )?;
            self.finish_scheduled_request(&work.request_id, Disposition::Succeeded, journal)?;
        } else {
            let due = self
                .now
                .checked_add(u64::from(calibration.checkpoint_minutes))
                .ok_or(EngineError::TransactionInvariantViolation)?;
            self.scheduled
                .schedule_logged(
                    self.now,
                    due,
                    EngineTask::RepairCheckpoint {
                        structure_id: id,
                        generation,
                    },
                    &mut journal.scheduler,
                )
                .map_err(EngineError::Schedule)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn stage_capacity_checks_time_and_allocators_at_the_boundary() {
        let max = u64::MAX;
        assert!(stage_capacity(SimMinute::new(max - 120), 2, 60, max - 4, max - 2).is_some());
        assert!(stage_capacity(SimMinute::new(max - 119), 2, 60, 0, 0).is_none());
        assert!(stage_capacity(SimMinute::new(0), 2, 60, max - 3, 0).is_none());
        assert!(stage_capacity(SimMinute::new(0), 2, 60, 0, max - 1).is_none());
    }
}
