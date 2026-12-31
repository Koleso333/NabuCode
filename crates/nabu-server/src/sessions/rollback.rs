//! Rolling a chat back to a message of the person: it leaves the history with all after it, and until the next
//! message it can be brought back. File changes of the agent and its subagents go back by their stored diffs.
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use nabu_protocol::{Event, Message, MessageWithParts, Part, RolledFile, SessionCompaction, SessionUndone, ToolState};
use serde::{Deserialize, Serialize};

use super::compact::Checkpoint;
use super::store::Doc;
use super::{Sessions, State, id, missing};
use crate::tools::shown;
use crate::tools::undo::{self, Change};

/// How long stopped subagents get to end their turns.
const STOPPING: Duration = Duration::from_secs(10);

/// What rollbacks took out of a session since its last message.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Undone {
    pub messages: Vec<MessageWithParts>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    compactions: Vec<SessionCompaction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    checkpoints: Vec<Checkpoint>,
    /// What the rollbacks themselves did to files, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    changes: Vec<Change>,
    /// Files that no longer match the history the model sees.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left: Vec<String>,
}

impl Undone {
    /// Tells the model of the files that keep changes its history no longer has.
    pub fn note(&self) -> Option<String> {
        (!self.left.is_empty()).then(|| format!("Files changed since the previous message: {}.", self.left.join(", ")))
    }

    fn summary(&self) -> SessionUndone {
        let files: HashSet<&Path> = self.changes.iter().map(|change| change.path.as_path()).collect();
        SessionUndone { messages: self.messages.iter().filter(|m| written(m)).count(), files: files.len() }
    }
}

impl Doc {
    pub(super) fn take_undone(&mut self) -> Option<Undone> {
        self.session.undone = None;
        self.undone.take()
    }

    pub(super) fn put_undone(&mut self, undone: Option<Undone>) {
        self.session.undone = undone.as_ref().map(Undone::summary);
        self.undone = undone;
    }

    /// Moves the messages from `at` on out of the history, with the compactions made after it.
    fn cut(&mut self, at: usize) {
        let mut messages = self.messages.split_off(at);
        let left: HashSet<&str> = self.messages.iter().map(|m| m.info.id()).collect();
        let (kept, mut compactions): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.session.compactions).into_iter().partition(|c| left.contains(c.after_message_id.as_str()));
        let (mut covered, mut checkpoints): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.older).into_iter().chain(self.compact.take()).partition(|c| left.contains(c.through.as_str()));
        self.session.compactions = kept;
        self.compact = covered.pop();
        self.older = covered;
        let mut undone = self.take_undone().unwrap_or_default();
        messages.append(&mut undone.messages);
        compactions.append(&mut undone.compactions);
        checkpoints.append(&mut undone.checkpoints);
        self.put_undone(Some(Undone { messages, compactions, checkpoints, ..undone }));
    }

    /// Brings back what `cut` moved out.
    fn uncut(&mut self) {
        let Some(undone) = self.take_undone() else { return };
        self.messages.extend(undone.messages);
        self.session.compactions.extend(undone.compactions);
        self.older.extend(self.compact.take());
        self.older.extend(undone.checkpoints);
        self.compact = self.older.pop();
    }
}

impl Sessions {
    /// The files a rollback to the person's `message` would restore.
    pub fn rollback_files(&self, id: &str, message: &str) -> Result<Vec<RolledFile>, String> {
        let (changes, directory) = {
            let state = self.state.lock().unwrap();
            let (_, since) = place(&state, id, message)?;
            (changes(&state, id, since), state.docs[id].session.directory.clone())
        };
        let directory = Path::new(&directory);
        let (files, kept) = undo::undo(&changes);
        Ok(files.iter().map(|file| file.file(directory)).chain(kept.iter().map(|path| undo::kept_file(directory, path))).collect())
    }

    /// Takes the person's `message` and all after it out of the chat, with `files` the agent's changes of files too; returns the message.
    pub async fn rollback(&self, id: &str, message: &str, files: bool) -> Result<MessageWithParts, String> {
        self.stop_since(id, message).await?;
        let mut state = self.state.lock().unwrap();
        let (at, since) = place(&state, id, message)?;
        let (undone, kept) = undo::undo(&changes(&state, id, since));
        let directory = state.docs[id].session.directory.clone();
        let mut docs = Vec::new();
        for id in Self::tree(&state, id).iter().skip(1) {
            let child = &state.docs[id];
            if let Some(at) = first_since(child, since).filter(|at| *at > 0) {
                let mut child = child.clone();
                child.cut(at);
                docs.push(child);
            }
        }
        let mut doc = state.docs[id].clone();
        let mut taken = doc.messages[at].clone();
        doc.cut(at);
        let record = doc.undone.as_mut().expect("just cut");
        let restored = if files { &undone[..] } else { &[] };
        record.changes.extend(restored.iter().map(undo::Undo::change));
        let left = undone.iter().filter(|_| !files).map(|file| &file.path).chain(&kept);
        record.left = if at == 0 { Vec::new() } else { left.map(|path| shown(Path::new(&directory), path)).collect() };
        doc.session.undone = Some(record.summary());
        docs.push(doc);
        self.swap(&mut state, docs, restored)?;
        // Notices the server added are not the person's to send again
        taken.parts.retain(|part| !matches!(part, Part::Text(text) if text.synthetic));
        self.store.link(id, taken.parts.iter_mut());
        Ok(taken)
    }

    /// Brings back what rollbacks took since the last message; returns the files changed since, which stay as they are.
    pub fn restore(&self, id: &str) -> Result<Vec<String>, String> {
        let mut state = self.state.lock().unwrap();
        idle(&state, id)?;
        let record = state.docs[id].undone.as_ref().ok_or("There is nothing to restore")?;
        let (files, kept) = undo::undo(&record.changes);
        let directory = state.docs[id].session.directory.clone();
        let mut docs: Vec<Doc> = Self::tree(&state, id).iter().rev().map(|id| &state.docs[id]).filter(|doc| doc.undone.is_some()).cloned().collect();
        docs.iter_mut().for_each(Doc::uncut);
        self.swap(&mut state, docs, &files)?;
        Ok(kept.iter().map(|path| shown(Path::new(&directory), path)).collect())
    }

    /// Writes the files and saves the changed sessions, all or none, and tells the clients.
    fn swap(&self, state: &mut State, mut docs: Vec<Doc>, files: &[undo::Undo]) -> Result<(), String> {
        undo::write(files)?;
        for at in 0..docs.len() {
            if let Err(error) = self.store.save_checked(&mut docs[at]) {
                for doc in &docs[..=at] {
                    self.store.save(state.docs.get_mut(&doc.session.id).expect("a changed copy of it"));
                }
                undo::put_back(files);
                return Err(error.to_string());
            }
        }
        for doc in docs {
            let session = doc.session.clone();
            state.docs.insert(session.id.clone(), doc);
            self.emit(Event::SessionHistory { directory: session.directory.clone(), session_id: session.id.clone() });
            self.emit(Event::SessionUpdated { session });
        }
        Ok(())
    }

    /// Stops the background work started after the message, and waits for its subagents to end.
    async fn stop_since(&self, id: &str, message: &str) -> Result<(), String> {
        let mut running = Vec::new();
        {
            let state = self.state.lock().unwrap();
            let (_, since) = place(&state, id, message)?;
            let age = Duration::from_millis(id::now().saturating_sub(since));
            for id in Self::tree(&state, id) {
                if let Some(jobs) = state.jobs.get(&id) {
                    running.extend(jobs.stop_since(age));
                }
            }
            running.iter().filter_map(|id| state.running.get(id)).for_each(|interrupt| interrupt.abort());
        }
        let ended = async {
            while running.iter().any(|id| self.state.lock().unwrap().running.contains_key(id)) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(STOPPING, ended).await.map_err(|_| "A subagent is still working".into())
    }

    /// Drops what rollbacks took once the chat went on: attachments and the sessions of its subagents too.
    pub(super) fn forget_undone(&self, state: &mut State, id: &str, undone: Option<Undone>) {
        let Some(undone) = undone else { return };
        let doc = &state.docs[id];
        let used = self.store.referenced(doc);
        let taken = Doc { messages: undone.messages, undone: None, queue: Vec::new(), ..doc.clone() };
        for name in self.store.referenced(&taken).difference(&used) {
            if let Some(path) = self.store.attachment(id, name) {
                let _ = std::fs::remove_file(path);
            }
        }
        let since = taken.messages.first().map_or(u64::MAX, |m| match &m.info {
            Message::User(user) => user.time.created,
            Message::Assistant(reply) => reply.time.created,
        });
        for id in Self::tree(state, id).into_iter().skip(1) {
            if state.docs[&id].session.time.created >= since {
                self.forget_subagent(state, &id);
            } else if let Some(child) = state.docs.get_mut(&id)
                && child.take_undone().is_some()
            {
                self.store.save(child);
            }
        }
    }

    fn forget_subagent(&self, state: &mut State, id: &str) {
        if let Err(error) = self.store.remove_many(&[id.to_owned()]) {
            eprintln!("[rollback] could not remove {id}: {error}");
        }
        state.jobs.remove(id);
        let _ = std::fs::remove_file(self.store.waits(id));
        if let Some(doc) = state.docs.remove(id) {
            self.emit(Event::SessionDeleted { session: doc.session });
        }
    }
}

fn idle(state: &State, id: &str) -> Result<(), String> {
    if !state.docs.contains_key(id) {
        return Err(missing(id));
    }
    if state.running.contains_key(id) {
        return Err("The session is still answering".into());
    }
    Ok(())
}

/// Where the person's message is in an idle session, and when it came.
fn place(state: &State, id: &str, message: &str) -> Result<(usize, u64), String> {
    idle(state, id)?;
    let found = state.docs[id].messages.iter().enumerate().find_map(|(at, m)| match &m.info {
        Message::User(user) if user.id == message => Some((at, user.time.created)),
        _ => None,
    });
    found.ok_or_else(|| format!("No message {message} of the person in the session"))
}

/// The first task a subagent got since the moment.
fn first_since(doc: &Doc, since: u64) -> Option<usize> {
    doc.messages.iter().position(|m| matches!(&m.info, Message::User(user) if user.time.created >= since))
}

/// Changes of files since the moment by the session and its subagents, oldest first, with those rolled back already.
fn changes(state: &State, id: &str, since: u64) -> Vec<Change> {
    let mut found: Vec<(u64, Change)> = Vec::new();
    for id in Sessions::tree(state, id) {
        let doc = &state.docs[&id];
        let tail = first_since(doc, since).map_or(&[][..], |at| &doc.messages[at..]);
        let undone = doc.undone.iter().flat_map(|undone| &undone.messages);
        for part in tail.iter().chain(undone).flat_map(|m| &m.parts) {
            let Part::Tool(tool) = part else { continue };
            let ToolState::Completed { metadata, time, .. } = &tool.state else { continue };
            let files = metadata["files"].as_array().into_iter().flatten();
            found.extend(files.filter_map(Change::read).map(|change| (time.end.unwrap_or(time.start), change)));
        }
    }
    found.sort_by_key(|(time, _)| *time);
    let rolled = state.docs[id].undone.iter().flat_map(|undone| undone.changes.clone());
    found.into_iter().map(|(_, change)| change).chain(rolled).collect()
}

/// Whether the person wrote the message, not the server on a notice.
fn written(message: &MessageWithParts) -> bool {
    matches!(message.info, Message::User(_)) && message.parts.iter().any(|part| !matches!(part, Part::Text(text) if text.synthetic))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::changes::Before;
    use nabu_protocol::{AssistantMessage, Completed, Created, ModelRef, Prompt, PromptPart, Span, TextPart, Tokens, ToolPart, UserMessage};
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tokio::sync::broadcast;

    struct Chat {
        root: PathBuf,
        sessions: Arc<Sessions>,
        id: String,
        events: broadcast::Receiver<Event>,
    }

    fn model() -> ModelRef {
        ModelRef { provider_id: "agentrouter".into(), model_id: "gpt-6.1-sol".into(), variant: None, fast: false }
    }

    impl Chat {
        async fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("nabu-rollback-{name}-{}", id::ascending("t")));
            std::fs::create_dir_all(root.join("project")).unwrap();
            let (sender, events) = broadcast::channel(1024);
            let sessions = super::super::run::tests::answering_sessions(&root, sender).await;
            let session = sessions.create(root.join("project").to_string_lossy().into_owned(), false, None, None).unwrap();
            Self { root, id: session.id, sessions, events }
        }

        fn file(&self, name: &str) -> PathBuf {
            self.root.join("project").join(name)
        }

        fn text(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.file(name)).ok()
        }

        fn with<T>(&self, id: &str, change: impl FnOnce(&mut Doc) -> T) -> T {
            change(self.sessions.state.lock().unwrap().docs.get_mut(id).unwrap())
        }

        fn ids(&self) -> Vec<String> {
            self.sessions.messages(&self.id).unwrap().iter().map(|m| m.info.id().to_owned()).collect()
        }

        /// A turn as if it was played: the person's text and an answer that writes the files.
        async fn turn(&self, session: &str, name: &str, writes: &[(&str, &str)]) {
            tokio::time::sleep(Duration::from_millis(3)).await;
            let (user, answer) = (format!("msg_{name}"), format!("msg_{name}_answer"));
            let place = |message: &str| (session.to_owned(), message.to_owned());
            let (session_id, message_id) = place(&user);
            let text = TextPart { id: format!("prt_{name}"), session_id, message_id, text: name.into(), time: None, sig: None, synthetic: false };
            let info = UserMessage { id: user.clone(), session_id: session.into(), time: Created { created: id::now() }, agent: "build".into(), model: model() };
            let parts = writes.iter().enumerate().map(|(n, (file, content))| {
                let args = json!({"path": file, "content": content});
                let directory = self.root.join("project");
                let before = Before::take(&directory, "write", &args).unwrap();
                std::fs::write(directory.join(file), content).unwrap();
                let (session_id, message_id) = place(&answer);
                let state = ToolState::Completed {
                    input: args,
                    output: "ok".into(),
                    attachments: Vec::new(),
                    title: "write".into(),
                    metadata: json!({"files": before.files(&directory)}),
                    time: Span { start: id::now(), end: Some(id::now()) },
                };
                Part::Tool(ToolPart { id: format!("prt_{name}_{n}"), session_id, message_id, call_id: format!("{name}{n}"), tool: "write".into(), state, args: String::new(), sig: None })
            });
            let reply = AssistantMessage {
                id: answer.clone(),
                session_id: session.into(),
                parent_id: user.clone(),
                provider_id: "none".into(),
                model_id: "none".into(),
                variant: None,
                agent: "build".into(),
                time: Completed { created: id::now(), completed: Some(id::now()) },
                tokens: Tokens::default(),
                cost: 0.0,
                finish: None,
                error: None,
            };
            let turn = [
                MessageWithParts { info: Message::User(info), parts: vec![Part::Text(text)] },
                MessageWithParts { info: Message::Assistant(reply), parts: parts.collect() },
            ];
            self.with(session, |doc| doc.messages.extend(turn));
            tokio::time::sleep(Duration::from_millis(3)).await;
        }

        fn compacted(&self, through: &str) {
            let checkpoint: Checkpoint = serde_json::from_value(json!({"through": through, "summary": through})).unwrap();
            self.with(&self.id, |doc| {
                let old = doc.compact.replace(checkpoint);
                doc.older.extend(old);
                doc.session.compactions.push(SessionCompaction {
                    id: format!("cmp_{through}"),
                    after_message_id: through.into(),
                    time: 1,
                    automatic: false,
                    model: model(),
                    model_name: "none".into(),
                    tokens_before: 2,
                    tokens_after: 1,
                    stopped: false,
                });
            });
        }

        fn checkpoints(&self) -> (Option<String>, usize, usize) {
            self.with(&self.id, |doc| (doc.compact.as_ref().map(|c| c.through.clone()), doc.older.len(), doc.session.compactions.len()))
        }

        fn undone(&self) -> Option<(usize, usize)> {
            self.sessions.get(&self.id).unwrap().undone.map(|undone| (undone.messages, undone.files))
        }
    }

    impl Drop for Chat {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[tokio::test]
    async fn a_chat_goes_back_with_its_files_and_returns_after_a_restart() {
        let mut chat = Chat::new("files").await;
        let id = chat.id.clone();
        chat.turn(&id, "1", &[("a.txt", "one\n")]).await;
        chat.turn(&id, "2", &[("a.txt", "two\n"), ("b.txt", "new\n")]).await;
        chat.turn(&id, "3", &[("a.txt", "three\n")]).await;
        let all = chat.ids();

        let shown = chat.sessions.rollback_files(&id, "msg_2").unwrap();
        let shown: Vec<_> = shown.iter().map(|f| (f.relative_path.as_str(), f.kind.as_str(), f.additions, f.deletions, f.kept)).collect();
        assert_eq!(shown, [("a.txt", "update", 1, 1, false), ("b.txt", "add", 1, 0, false)]);
        assert!(chat.sessions.rollback(&id, "msg_2_answer", true).await.is_err(), "only to the person's messages");

        let taken = chat.sessions.rollback(&id, "msg_3", true).await.unwrap();
        assert!(matches!(&taken.parts[0], Part::Text(text) if text.text == "3"));
        assert_eq!((chat.text("a.txt").unwrap(), chat.undone()), ("two\n".into(), Some((1, 1))));
        chat.sessions.rollback(&id, "msg_2", true).await.unwrap();
        assert_eq!((chat.text("a.txt").unwrap(), chat.text("b.txt"), chat.undone()), ("one\n".into(), None, Some((2, 2))));
        assert_eq!(chat.ids(), all[..2]);
        let mut told = false;
        while let Ok(event) = chat.events.try_recv() {
            told |= matches!(event, Event::SessionHistory { .. });
        }
        assert!(told);

        let saved = chat.sessions.store.load_one(&id).unwrap();
        chat.with(&id, |doc| *doc = saved);
        assert_eq!(chat.sessions.restore(&id).unwrap(), Vec::<String>::new());
        assert_eq!((chat.text("a.txt").unwrap(), chat.text("b.txt").unwrap()), ("three\n".into(), "new\n".into()));
        assert_eq!((chat.ids(), chat.undone()), (all, None));
        assert!(chat.sessions.restore(&id).is_err());
    }

    #[tokio::test]
    async fn files_left_changed_are_told_and_a_later_rollback_still_takes_them_back() {
        let chat = Chat::new("left").await;
        let id = chat.id.clone();
        chat.turn(&id, "1", &[("a.txt", "one\n")]).await;
        chat.turn(&id, "2", &[("b.txt", "b\n")]).await;
        chat.turn(&id, "3", &[("a.txt", "three\n"), ("c.txt", "c\n")]).await;
        std::fs::write(chat.file("c.txt"), "mine\n").unwrap();
        chat.sessions.rollback(&id, "msg_3", false).await.unwrap();
        let note = |chat: &Chat| chat.with(&id, |doc| doc.undone.as_ref().unwrap().note());
        assert_eq!(note(&chat).unwrap(), "Files changed since the previous message: a.txt, c.txt.");
        assert_eq!((chat.text("a.txt").unwrap(), chat.undone()), ("three\n".into(), Some((1, 0))));
        chat.sessions.rollback(&id, "msg_2", true).await.unwrap();
        assert_eq!((chat.text("a.txt").unwrap(), chat.text("b.txt"), chat.text("c.txt").unwrap()), ("one\n".into(), None, "mine\n".into()));
        assert_eq!(note(&chat).unwrap(), "Files changed since the previous message: c.txt.");
        std::fs::write(chat.file("a.txt"), "other\n").unwrap();
        assert_eq!(chat.sessions.restore(&id).unwrap(), ["a.txt"]);
        assert_eq!((chat.text("a.txt").unwrap(), chat.text("b.txt").unwrap(), chat.ids().len()), ("other\n".into(), "b\n".into(), 6));
    }

    #[tokio::test]
    async fn compactions_go_back_to_the_one_that_still_fits() {
        let chat = Chat::new("compact").await;
        let id = chat.id.clone();
        for name in ["1", "2", "3"] {
            chat.turn(&id, name, &[]).await;
            chat.compacted(&format!("msg_{name}_answer"));
        }
        assert_eq!(chat.checkpoints(), (Some("msg_3_answer".into()), 2, 3));
        chat.sessions.rollback(&id, "msg_3", true).await.unwrap();
        assert_eq!(chat.checkpoints(), (Some("msg_2_answer".into()), 1, 2));
        chat.sessions.rollback(&id, "msg_1", true).await.unwrap();
        assert_eq!(chat.checkpoints(), (None, 0, 0));
        chat.sessions.restore(&id).unwrap();
        assert_eq!(chat.checkpoints(), (Some("msg_3_answer".into()), 2, 3));
    }

    #[tokio::test]
    async fn subagents_go_back_with_their_agent_and_the_next_message_drops_what_was_taken() {
        let chat = Chat::new("subs").await;
        let id = chat.id.clone();
        chat.turn(&id, "1", &[]).await;
        let old = chat.sessions.create_child(&id, "old", None).unwrap().id;
        chat.turn(&old, "o1", &[("old.txt", "1\n")]).await;
        chat.turn(&id, "2", &[]).await;
        chat.turn(&old, "o2", &[("old.txt", "2\n")]).await;
        let new = chat.sessions.create_child(&id, "new", None).unwrap().id;
        chat.turn(&new, "n1", &[("new.txt", "n\n")]).await;

        let count = |id: &str| chat.sessions.messages(id).map(|m| m.len());
        chat.sessions.rollback(&id, "msg_2", true).await.unwrap();
        assert_eq!((chat.text("old.txt").unwrap(), chat.text("new.txt")), ("1\n".into(), None));
        assert_eq!((count(&old), count(&new)), (Ok(2), Ok(2)));
        chat.sessions.restore(&id).unwrap();
        assert_eq!((chat.text("old.txt").unwrap(), chat.text("new.txt").unwrap(), count(&old)), ("2\n".into(), "n\n".into(), Ok(4)));

        chat.sessions.rollback(&id, "msg_2", false).await.unwrap();
        {
            let mut state = chat.sessions.state.lock().unwrap();
            let undone = state.docs.get_mut(&id).unwrap().take_undone();
            chat.sessions.forget_undone(&mut state, &id, undone);
        }
        assert!(count(&new).is_err() && chat.undone().is_none());
        assert_eq!(count(&old), Ok(2));
        assert!(chat.with(&old, |doc| doc.undone.is_none()));
        assert!(chat.sessions.restore(&id).is_err());
    }

    #[tokio::test]
    async fn the_next_message_tells_of_changed_files_and_ends_the_restoring() {
        let mut chat = Chat::new("next").await;
        let id = chat.id.clone();
        chat.turn(&id, "1", &[]).await;
        chat.turn(&id, "2", &[("a.txt", "a\n")]).await;
        chat.sessions.rollback(&id, "msg_2", false).await.unwrap();
        let parts = vec![PromptPart::Text { id: id::ascending("prt"), text: "Go on".into() }];
        chat.sessions.prompt(Prompt { session_id: id.clone(), message_id: id::ascending("msg"), agent: "build".into(), model: model(), parts }).unwrap();
        assert!(chat.undone().is_none() && chat.sessions.restore(&id).is_err());
        assert!(chat.sessions.rollback_files(&id, "msg_1").is_err(), "not while it answers");
        tokio::time::timeout(Duration::from_secs(10), async {
            while !matches!(chat.events.recv().await.unwrap(), Event::SessionStatus { status: nabu_protocol::SessionStatus::Idle, .. }) {}
        })
        .await
        .unwrap();
        let messages = chat.sessions.messages(&id).unwrap();
        assert_eq!(messages.len(), 4);
        assert!(messages[2].parts.iter().any(|p| matches!(p, Part::Text(t) if t.synthetic && t.text == "Files changed since the previous message: a.txt.")));
        assert_eq!(chat.sessions.rollback_files(&id, "msg_1").unwrap().len(), 0, "the dropped tail is gone with its edits");
    }

    #[tokio::test]
    async fn a_failed_save_changes_neither_the_chat_nor_the_files() {
        let chat = Chat::new("save").await;
        let id = chat.id.clone();
        chat.turn(&id, "1", &[("a.txt", "one\n")]).await;
        let sessions = chat.root.join("sessions");
        let blocked = sessions.join(format!("{id}.json.tmp"));
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(chat.sessions.rollback(&id, "msg_1", true).await.is_err());
        assert_eq!((chat.text("a.txt").unwrap(), chat.ids().len(), chat.undone()), ("one\n".into(), 2, None));
        std::fs::remove_dir(&blocked).unwrap();
        chat.sessions.rollback(&id, "msg_1", true).await.unwrap();
        assert_eq!((chat.text("a.txt"), chat.ids().len()), (None, 0));
    }
}
