//! Memory: notes from earlier sessions in the folders of NabuCode, Claude Code and Codex.
//! The model gets their indexes as facts; it reads and writes notes with the file tools.

use std::path::{Path, PathBuf};

use nabu_protocol::{SkillHarness, SkillScope, SkillSource};

use crate::prompt::git;

const INDEX: &str = "MEMORY.md";
/// What Codex itself reads first; its MEMORY.md is a longer registry.
const CODEX_INDEX: &str = "memory_summary.md";

/// Claude Code's own limits, so both agents see the same part of an index.
const MAX_LINES: usize = 200;
const MAX_BYTES: usize = 25_000;

const NOTES: &str = "Memory is notes from earlier sessions, written by agents: `project` about this project, `global` for all projects. \
A note is a .md file next to its MEMORY.md and starts with a header:
---
name: ui-typecheck
description: One line about the note
---
MEMORY.md has one line per note: `- [UI typecheck](ui-typecheck.md) — what the note is about`. \
It is shown here as of the start of the chat or its last compaction.";

const CODEX: &str = "The readonly one is Codex's: it rewrites these files itself. MEMORY.md next to it has the details.";

/// Folders the sources are looked for in.
pub struct Places<'a> {
    pub home: &'a Path,
    /// NabuCode's own notes.
    pub nabu: &'a Path,
    /// `None` for a session without a project.
    pub project: Option<&'a Path>,
}

/// Claude Code's notes first; Codex's are off until turned on.
pub fn default_sources() -> Vec<SkillSource> {
    use SkillHarness::{Claude, Codex, Nabucode};
    [(Claude, SkillScope::Project), (Nabucode, SkillScope::Project), (Nabucode, SkillScope::Global), (Codex, SkillScope::Global)]
        .map(|(harness, scope)| SkillSource { harness, scope, enabled: harness != Codex })
        .into()
}

/// The indexes of the enabled sources with what they are; empty when there is none to show.
pub fn text(sources: &[SkillSource], places: &Places) -> String {
    let (mut blocks, mut notes, mut codex, mut project) = (Vec::new(), false, false, false);
    for source in sources.iter().filter(|s| s.enabled) {
        let Some(path) = index_path(source, places) else { continue };
        let index = std::fs::read_to_string(&path).unwrap_or_default();
        let index = index.trim_start_matches('\u{feff}').trim();
        // Empty ones show only where a first note would go
        let target = match source.scope {
            SkillScope::Project => !std::mem::replace(&mut project, true),
            _ => source.harness == SkillHarness::Nabucode,
        };
        if index.is_empty() && !target {
            continue;
        }
        let readonly = source.harness == SkillHarness::Codex;
        (codex, notes) = (codex || readonly, notes || !readonly);
        blocks.push(block(&path, source.scope, readonly, index));
    }
    blocks.extend(notes.then(|| NOTES.to_owned()));
    blocks.extend(codex.then(|| CODEX.to_owned()));
    blocks.join("\n\n")
}

fn block(path: &Path, scope: SkillScope, readonly: bool, index: &str) -> String {
    let scope = if scope == SkillScope::Project { "project" } else { "global" };
    let readonly = if readonly { " readonly=\"true\"" } else { "" };
    let index = if index.is_empty() { "(empty)".into() } else { shortened(index) };
    format!("<memory source=\"{}\" scope=\"{scope}\"{readonly}>\n{index}\n</memory>", path.display())
}

/// Whole lines up to the limits, saying what was left out.
fn shortened(index: &str) -> String {
    let mut size = 0;
    let fits = |line: &&str| {
        size += line.len() + 1;
        size <= MAX_BYTES
    };
    let shown: Vec<&str> = index.lines().take(MAX_LINES).take_while(fits).collect();
    let total = index.lines().count();
    let mut text = shown.join("\n");
    if shown.len() < total {
        text.push_str(&format!("\n(shown {} of {total} lines; the rest is in the file)", shown.len()));
    }
    text
}

/// The source's index file, there or not; `None` when the source has no place for this session.
fn index_path(source: &SkillSource, places: &Places) -> Option<PathBuf> {
    match (source.harness, source.scope) {
        (SkillHarness::Claude, SkillScope::Project) => Some(claude_folder(places.home, places.project?)?.join(INDEX)),
        (SkillHarness::Nabucode, SkillScope::Project) => Some(places.nabu.join(key(places.project?)).join(INDEX)),
        (SkillHarness::Nabucode, SkillScope::Global) => Some(places.nabu.join("global").join(INDEX)),
        (SkillHarness::Codex, SkillScope::Global) => Some(places.home.join(".codex").join("memories").join(CODEX_INDEX)),
        _ => None,
    }
}

/// Where Claude Code keeps the project's notes; `None` on a computer without Claude Code.
fn claude_folder(home: &Path, project: &Path) -> Option<PathBuf> {
    let claude = home.join(".claude");
    if !claude.is_dir() {
        return None;
    }
    let settings = std::fs::read(claude.join("settings.json")).unwrap_or_default();
    let settings: serde_json::Value = serde_json::from_slice(&settings).unwrap_or_default();
    let chosen = settings["autoMemoryDirectory"].as_str().and_then(|path| match path.strip_prefix("~/") {
        Some(rest) => Some(home.join(rest)),
        None => Some(PathBuf::from(path)).filter(|p| p.is_absolute()),
    });
    Some(chosen.unwrap_or_else(|| claude.join("projects").join(key(project)).join("memory")))
}

/// Claude Code's folder name for a project: its root with everything but ASCII letters and digits as dashes.
fn key(directory: &Path) -> String {
    let root = git::main_root(directory).unwrap_or_else(|| directory.components().collect());
    root.to_string_lossy()
        .encode_utf16()
        .map(|unit| u8::try_from(unit).ok().filter(u8::is_ascii_alphanumeric).map_or('-', char::from))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nabucode-memory-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn keys_match_claude_codes_folders() {
        if cfg!(windows) {
            assert_eq!(key(Path::new(r"C:\src\No Such\Я.x\")), "C--src-No-Such---x");
        }
        assert!(key(Path::new("/a/б😀")).ends_with("-a----"), "one dash per UTF-16 unit");
    }

    #[test]
    fn worktrees_share_the_memory_of_their_repository() {
        let root = temp("worktree");
        let (main, tree) = (root.join("main"), root.join("tree"));
        write(main.join(".git/worktrees/tree/commondir"), "../..\n");
        write(tree.join(".git"), &format!("gitdir: {}\n", main.join(".git/worktrees/tree").display()));
        std::fs::create_dir_all(tree.join("app")).unwrap();
        assert_eq!(key(&tree.join("app")), key(&main));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn sources_show_their_indexes_and_where_a_first_note_goes() {
        let root = temp("sources");
        let (home, nabu, project) = (root.join("home"), root.join("nabu"), root.join("work"));
        std::fs::create_dir_all(&project).unwrap();
        let places = Places { home: &home, nabu: &nabu, project: Some(&project) };
        let count = |text: &str| text.matches("<memory ").count();

        let without_claude = text(&default_sources(), &places);
        assert!(!without_claude.contains(".claude") && !home.exists(), "Claude Code's folder is not made up");
        assert_eq!((count(&without_claude), without_claude.matches("(empty)").count()), (2, 2));

        let claude = home.join(".claude").join("projects").join(key(&project)).join("memory").join(INDEX);
        write(claude.clone(), "\u{feff}- [One](one.md) — first\n");
        write(home.join(".codex/memories/memory_summary.md"), "codex summary");
        let shown = text(&default_sources(), &places);
        assert_eq!(count(&shown), 2, "the empty project folder of NabuCode is left out");
        assert!(shown.contains(&format!("source=\"{}\" scope=\"project\">\n- [One]", claude.display())));
        assert!(shown.ends_with(NOTES) && !shown.contains("codex"));

        let everywhere: Vec<_> = default_sources().into_iter().map(|s| SkillSource { enabled: true, ..s }).collect();
        let shown = text(&everywhere, &places);
        assert!(shown.contains("scope=\"global\" readonly=\"true\">\ncodex summary") && shown.ends_with(CODEX));

        let no_project = text(&default_sources(), &Places { project: None, ..places });
        assert!(count(&no_project) == 1 && no_project.contains("scope=\"global\""));
        let off: Vec<_> = default_sources().into_iter().map(|s| SkillSource { enabled: false, ..s }).collect();
        assert_eq!(text(&off, &Places { home: &home, nabu: &nabu, project: Some(&project) }), "");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn claude_codes_own_folder_setting_is_followed() {
        let home = temp("setting");
        write(home.join(".claude/settings.json"), r#"{"autoMemoryDirectory": "~/notes"}"#);
        assert_eq!(claude_folder(&home, Path::new("/work")), Some(home.join("notes")));
        write(home.join(".claude/settings.json"), r#"{"autoMemoryDirectory": "notes"}"#);
        assert!(claude_folder(&home, Path::new("/work")).unwrap().starts_with(home.join(".claude")));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_long_index_is_cut_by_lines_and_says_so() {
        assert_eq!(shortened("a\nb"), "a\nb");
        let many = vec!["line"; 250].join("\n");
        assert!(shortened(&many).ends_with("line\n(shown 200 of 250 lines; the rest is in the file)"));
        let long = vec!["я".repeat(500); 30].join("\n");
        let cut = shortened(&long);
        assert!(cut.len() < MAX_BYTES + 100 && cut.ends_with("(shown 24 of 30 lines; the rest is in the file)"));
    }
}
