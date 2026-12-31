use super::*;
use crate::model::{ActorId, StructureId};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum KnowledgeSource {
    DirectObservation,
    ToldBy(ActorId),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeRecord {
    pub structure_id: StructureId,
    pub condition: u16,
    pub source: KnowledgeSource,
    pub observed_at: Option<SimMinute>,
    pub received_at: SimMinute,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Message {
    sender: ActorId,
    recipient: ActorId,
    structure: StructureId,
    condition: u16,
    observed_at: Option<SimMinute>,
    start_event: EventId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observe {
    structure_id: StructureId,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tell {
    recipient_id: ActorId,
    structure_id: StructureId,
    condition: u16,
}

impl Engine {
    pub fn knowledge_of(&self, actor: &ActorId) -> &[KnowledgeRecord] {
        self.knowledge.get(actor).map_or(&[], Vec::as_slice)
    }

    fn same_place(&self, a: &ActorId, b: &ActorId) -> bool {
        a != b
            && matches!((self.world.actor(a).map(|a| &a.position), self.world.actor(b).map(|a| &a.position)),
            (Some(Position::AtLocation(x)), Some(Position::AtLocation(y))) if x == y)
    }

    pub(super) fn knowledge_action(
        &mut self,
        p: ProposedInteraction,
        journal: &mut AdvanceJournal,
    ) -> Result<OperationResolution, EngineError> {
        let request = p.request_id;
        let actor = p.actor_id;
        let effect = &p.desired_effects[0];
        let event = if effect.kind == "observe_structure" {
            let Ok(obs) = serde_json::from_value::<Observe>(effect.payload.clone()) else {
                return Ok(self.rejected(request, "invalid_observation"));
            };
            if !self.at_structure(&actor, &obs.structure_id) {
                return Ok(self.rejected(request, "observation_unavailable"));
            }
            let Some((condition, _)) = self.world.structure_condition(&obs.structure_id) else {
                return Ok(self.rejected(request, "observation_unavailable"));
            };
            let event = self.emit_event(
                WorldEventKind::StructureObserved {
                    structure_id: obs.structure_id.clone(),
                    condition,
                },
                Some(actor.clone()),
                Some(request.clone()),
                vec![],
                journal,
            )?;
            journal.undo.push(EngineUndo::Knowledge {
                previous_len: self.knowledge.get(&actor).map(Vec::len),
                actor_id: actor.clone(),
            });
            self.knowledge
                .entry(actor)
                .or_default()
                .push(KnowledgeRecord {
                    structure_id: obs.structure_id,
                    condition,
                    source: KnowledgeSource::DirectObservation,
                    observed_at: Some(self.now),
                    received_at: self.now,
                });
            event
        } else {
            let Ok(tell) = serde_json::from_value::<Tell>(effect.payload.clone()) else {
                return Ok(self.rejected(request, "invalid_message"));
            };
            if tell.structure_id.as_str().trim().is_empty() {
                return Ok(self.rejected(request, "invalid_message"));
            }
            if !self.same_place(&actor, &tell.recipient_id) {
                return Ok(self.rejected(request, "contact_unavailable"));
            }
            let Some(due) = self.now.checked_add(1) else {
                return Ok(self.rejected(request, "time_overflow"));
            };
            if self.scheduled.next_sequence().checked_add(1).is_none()
                || self.next_event_sequence.checked_add(2).is_none()
            {
                return Ok(self.rejected(request, "sequence_exhausted"));
            }
            let observed_at = self
                .knowledge_of(&actor)
                .iter()
                .rev()
                .find(|r| {
                    r.structure_id == tell.structure_id
                        && r.condition == tell.condition
                        && r.source == KnowledgeSource::DirectObservation
                })
                .and_then(|r| r.observed_at);
            self.scheduled
                .schedule_logged(
                    self.now,
                    due,
                    EngineTask::MessageDelivery {
                        request_id: request.clone(),
                    },
                    &mut journal.scheduler,
                )
                .map_err(EngineError::Schedule)?;
            let event = self.emit_event(
                WorldEventKind::MessageStarted {
                    recipient_id: tell.recipient_id.clone(),
                    structure_id: tell.structure_id.clone(),
                    condition: tell.condition,
                },
                Some(actor.clone()),
                Some(request.clone()),
                vec![],
                journal,
            )?;
            self.messages.insert(
                request.clone(),
                Message {
                    sender: actor,
                    recipient: tell.recipient_id,
                    structure: tell.structure_id,
                    condition: tell.condition,
                    observed_at,
                    start_event: event,
                },
            );
            event
        };
        Ok(OperationResolution {
            request_id: request,
            disposition: Disposition::Succeeded,
            event_ids: vec![event],
            actor_feedback: "Action accepted.".to_owned(),
            diagnostic_cause: None,
        })
    }

    pub(super) fn interrupt_messages(
        &mut self,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
        let invalid: Vec<_> = self
            .messages
            .iter()
            .filter(|(_, m)| !self.same_place(&m.sender, &m.recipient))
            .map(|(id, m)| (id.clone(), m.clone()))
            .collect();
        for (id, m) in invalid {
            self.emit_event(
                WorldEventKind::MessageInterrupted {
                    recipient_id: m.recipient,
                },
                None,
                None,
                vec![m.start_event],
                journal,
            )?;
            self.messages.remove(&id);
            self.finish_scheduled_request(&id, Disposition::Interrupted, journal)?;
        }
        Ok(())
    }

    pub(super) fn deliver_message(
        &mut self,
        id: RequestId,
        journal: &mut AdvanceJournal,
    ) -> Result<(), EngineError> {
        let Some(m) = self.messages.get(&id).cloned() else {
            return Ok(());
        };
        if !self.same_place(&m.sender, &m.recipient) {
            return self.interrupt_messages(journal);
        }
        self.emit_event(
            WorldEventKind::MessageDelivered {
                recipient_id: m.recipient.clone(),
                structure_id: m.structure.clone(),
            },
            None,
            None,
            vec![m.start_event],
            journal,
        )?;
        journal.undo.push(EngineUndo::Knowledge {
            previous_len: self.knowledge.get(&m.recipient).map(Vec::len),
            actor_id: m.recipient.clone(),
        });
        self.knowledge
            .entry(m.recipient)
            .or_default()
            .push(KnowledgeRecord {
                structure_id: m.structure,
                condition: m.condition,
                source: KnowledgeSource::ToldBy(m.sender),
                observed_at: m.observed_at,
                received_at: self.now,
            });
        self.messages.remove(&id);
        self.finish_scheduled_request(&id, Disposition::Succeeded, journal)
    }
}
