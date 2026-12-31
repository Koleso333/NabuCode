//! Messages the person sends while a session answers: they wait here, reach the model at its next step,
//! or start the next turn when the answer ends first.
use crate::route::Convert;
use std::sync::Arc;

use nabu_protocol::{Created, Event, Message, MessageWithParts, Prompt, PromptPart, UserMessage};
use sha2::{Digest, Sha256};

use super::rollback::Undone;
use super::{Sessions, State, id, note_part, part_of};

pub(super) fn fingerprint(prompt: &Prompt) -> String {
    let digest = Sha256::digest(serde_json::to_vec(prompt).expect("serializable prompt"));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl super::store::Doc {
    pub(super) fn duplicate(&self, id: &str, digest: &str) -> Result<bool, String> {
        if let Some(known) = self.accepted.get(id) {
            return if known == digest { Ok(true) } else { Err("Message ID already used with different content".into()) };
        }
        if self.messages.iter().any(|message| message.info.id() == id) {
            return Err("Message ID already in history".into());
        }
        Ok(false)
    }
}

impl Sessions {
    pub fn accepted(&self, session: &str, message: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.docs.get(session).is_some_and(|doc| doc.accepted.contains_key(message))
    }

    /// Queued messages of a session, oldest first.
    pub fn queue(&self, session: &str) -> Vec<Prompt> {
        let queue = self.state.lock().unwrap().docs.get(session).map(|doc| doc.queue.clone()).unwrap_or_default();
        self.store.link_queue(session, queue)
    }

    /// Takes a prompt back out of the queue; fails when it already went to the model.
    pub fn dequeue(&self, session: &str, message: &str) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let mut next = state.queue.get(session).cloned().unwrap_or_default();
        let at = next.iter().position(|p| p.message_id == message).ok_or("The message was already sent")?;
        let removed = next.remove(at);
        let doc = state.docs.get_mut(session).ok_or_else(|| super::missing(session))?;
        let previous = doc.queue.clone();
        let receipt = doc.accepted.remove(message);
        doc.queue.retain(|p| p.message_id != message);
        if let Err(error) = self.store.save_checked(doc) {
            doc.queue = previous;
            if let Some(value) = receipt { doc.accepted.insert(message.into(), value); }
            return Err(error.to_string());
        }
        let used = self.store.referenced(doc);
        for part in removed.parts {
            if let PromptPart::File { url, .. } = part
                && let Some(name) = url.strip_prefix("attachment:")
                && !used.contains(name)
                && let Some(path) = self.store.attachment(session, name)
            {
                let _ = std::fs::remove_file(path);
            }
        }
        state.queue.insert(session.into(), next);
        self.announce_queue(&state, session);
        Ok(())
    }

    /// Queued prompts keep the order they were written in, so one taken back and sent again returns to its place.
    pub(super) fn enqueue(&self, state: &mut State, prompt: Prompt) -> Result<(), String> {
        let session = prompt.session_id.clone();
        let doc = state.docs.get_mut(&session).ok_or_else(|| super::missing(&session))?;
        let at = doc.queue.partition_point(|p| p.message_id < prompt.message_id);
        doc.queue.insert(at, prompt.clone());
        if let Err(error) = self.store.save_checked(doc) {
            doc.queue.remove(at);
            return Err(error.to_string());
        }
        let queue = state.queue.entry(session.clone()).or_default();
        let at = queue.partition_point(|queued| queued.message_id < prompt.message_id);
        queue.insert(at, prompt);
        self.announce_queue(state, &session);
        Ok(())
    }

    /// Claims entries for delivery. The document retains them until their history write succeeds.
    pub(super) fn take_queue(&self, state: &mut State, session: &str) -> Vec<Prompt> {
        if state.traffic_off {
            return Vec::new();
        }
        let queue = state.queue.remove(session).unwrap_or_default();
        let ahead = state.interrupting.remove(session);
        let (queued, waiting): (Vec<_>, Vec<_>) = match ahead.filter(|id| queue.iter().any(|prompt| &prompt.message_id == id)) {
            Some(id) => queue.into_iter().partition(|prompt| prompt.message_id == id),
            None => (queue, Vec::new()),
        };
        if !waiting.is_empty() {
            state.queue.insert(session.into(), waiting);
            state.held.insert(session.into());
        }
        queued
    }

    fn restore_queued(&self, session: &str, reason: String) {
        self.emit(Event::SessionWarning { session_id: session.into(), message: reason });
        let mut state = self.state.lock().unwrap();
        if let Some(doc) = state.docs.get(session) {
            let queue = doc.queue.clone();
            state.queue.insert(session.into(), queue);
            self.announce_queue(&state, session);
        }
    }

    /// Stores the queue as the person's messages between two steps of the running turn; true when there was one.
    /// `note` goes to the model before the first of them.
    pub(super) fn deliver_queue(&self, session: &str, note: Option<&str>) -> bool {
        let queued = {
            let mut state = self.state.lock().unwrap();
            if state.held.remove(session) {
                return false;
            }
            self.take_queue(&mut state, session)
        };
        let notes = std::iter::once(note).chain(std::iter::repeat(None));
        let mut last = None;
        for (prompt, note) in queued.into_iter().zip(notes) {
            match self.store_queued(prompt, note) {
                Ok(id) => last = Some(id),
                Err(reason) => {
                    self.restore_queued(session, reason);
                    break;
                }
            }
        }
        let Some(last) = last else { return false; };
        self.state.lock().unwrap().delivered.insert(session.into(), last);
        true
    }

    /// Sends what waited for the ended turn: all but the last are stored as they are, the last starts the next turn.
    pub(super) fn send_queue(self: &Arc<Self>, mut queued: Vec<Prompt>) {
        let Some(last) = queued.pop() else { return };
        let session = last.session_id.clone();
        for prompt in queued {
            if let Err(reason) = self.store_queued(prompt, None) {
                self.restore_queued(&session, reason);
                return;
            }
        }
        if let Err(reason) = self.start_prompt(last, true) {
            self.restore_queued(&session, reason);
        }
    }

    fn store_queued(&self, prompt: Prompt, note: Option<&str>) -> Result<String, String> {
        let session = prompt.session_id.clone();
        self.models.check_enabled(&prompt.model.convert())?;
        let marked = self.marked(&prompt)?;
        let mut state = self.state.lock().unwrap();
        let doc = state.docs.get_mut(&session).ok_or_else(|| super::missing(&session))?;
        let last = doc.messages.last().map_or("", |m| m.info.id());
        let user = UserMessage {
            id: id::ascending_after("msg", last),
            session_id: session.clone(),
            time: Created { created: id::now() },
            agent: prompt.agent,
            model: prompt.model,
        };
        let changed = doc.undone.as_ref().and_then(Undone::note);
        let notes = note.map(str::to_owned).into_iter().chain(changed).map(|text| note_part(text, &session, &user.id));
        let mut parts: Vec<_> = notes.chain(prompt.parts.into_iter().filter_map(|part| part_of(part, &session, &user.id, &marked))).collect();
        self.store.keep(&session, &mut parts);
        let at = doc.queue.iter().position(|p| p.message_id == prompt.message_id).ok_or("Missing queued message")?;
        let pending = doc.queue.remove(at);
        doc.messages.push(MessageWithParts { info: Message::User(user.clone()), parts: parts.clone() });
        let undone = doc.take_undone();
        if let Err(error) = self.store.save_checked(doc) {
            doc.put_undone(undone);
            doc.messages.pop();
            doc.queue.insert(at, pending);
            return Err(error.to_string());
        }
        let directory = doc.session.directory.clone();
        self.announce_queue(&state, &session);
        self.forget_undone(&mut state, &session, undone);
        drop(state);
        self.store.link(&session, parts.iter_mut());
        self.emit(Event::MessageUpdated { directory: directory.clone(), message: Message::User(user.clone()) });
        for part in parts {
            self.emit(Event::PartUpdated { directory: directory.clone(), part });
        }
        Ok(user.id)
    }

    /// The person's message delivered since the turn last asked, which the next step answers under.
    pub(super) fn take_delivered(&self, session: &str) -> Option<String> {
        self.state.lock().unwrap().delivered.remove(session)
    }

    pub(super) fn announce_queue(&self, state: &State, session: &str) {
        let Some(doc) = state.docs.get(session) else { return };
        self.emit(Event::QueueUpdated {
            directory: doc.session.directory.clone(),
            session_id: session.into(),
            queue: self.store.link_queue(session, doc.queue.clone()),
        });
    }
}
