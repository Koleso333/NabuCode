//! What a session's model is told about its memory.

use std::path::Path;

use nabu_protocol::SkillSource;

use super::Sessions;
use super::marks::unrepeated;
use super::store::Doc;
use crate::memory::{self, Places};

impl Sessions {
    pub fn set_memory_sources(&self, sources: Vec<SkillSource>) -> Result<(), String> {
        unrepeated(&sources)?;
        self.state.lock().unwrap().memory_sources = sources;
        Ok(())
    }

    /// The session's memory text, gathered when first needed and again after a compaction.
    pub(super) fn memory(&self, id: &str) -> String {
        let mut state = self.state.lock().unwrap();
        let sources = state.memory_sources.clone();
        let Some(doc) = state.docs.get_mut(id) else {
            return String::new();
        };
        if doc.memory.is_none() {
            doc.memory = Some(if remembers(doc) { self.gather(doc, &sources) } else { String::new() });
        }
        doc.memory.clone().unwrap_or_default()
    }

    fn gather(&self, doc: &Doc, sources: &[SkillSource]) -> String {
        let Some(home) = dirs::home_dir() else {
            return String::new();
        };
        let project = (!doc.session.no_project).then(|| Path::new(&doc.session.directory));
        memory::text(sources, &Places { home: &home, nabu: &self.notes, project })
    }
}

/// Temporary sessions leave no traces, a subagent hears what it needs from its agent, and notes are no use without `read`.
fn remembers(doc: &Doc) -> bool {
    let reads = doc.tools.as_ref().is_none_or(|tools| tools.iter().any(|tool| tool == "read"));
    reads && !doc.session.temporary && doc.session.parent_id.is_none()
}
