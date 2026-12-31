//! Takes back what `edit` and `write` did to files, by their stored diffs: changes others made elsewhere in a file stay.
use std::path::{Path, PathBuf};

use nabu_protocol::RolledFile;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::changes::{Diff, diff};
use super::shown;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Add,
    Update,
    Delete,
}

/// One change of a file, enough to take it back.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Change {
    pub path: PathBuf,
    kind: Kind,
    /// Between texts with LF line ends.
    patch: String,
    /// How the lines of a deleted file ended.
    #[serde(default)]
    crlf: bool,
}

impl Change {
    /// From the metadata of an `edit` or `write` call.
    pub fn read(file: &Value) -> Option<Self> {
        Some(Self {
            path: file["filePath"].as_str()?.into(),
            kind: Kind::deserialize(&file["type"]).ok()?,
            patch: file["patch"].as_str()?.into(),
            crlf: false,
        })
    }
}

/// What a file on disk becomes; `None` is a missing file.
pub struct Undo {
    pub path: PathBuf,
    was: Option<String>,
    becomes: Option<String>,
}

impl Undo {
    /// The undo itself as a change, to take it back in turn.
    pub fn change(&self) -> Change {
        let kind = match (&self.was, &self.becomes) {
            (None, _) => Kind::Add,
            (_, None) => Kind::Delete,
            _ => Kind::Update,
        };
        Change {
            path: self.path.clone(),
            kind,
            patch: diff("", &plain(&self.was), &plain(&self.becomes)).patch,
            crlf: self.was.as_deref().is_some_and(|text| text.contains("\r\n")),
        }
    }

    /// The change being taken back, as the person reads it.
    pub fn file(&self, directory: &Path) -> RolledFile {
        let name = shown(directory, &self.path);
        let Diff { patch, additions, deletions } = diff(&name, &plain(&self.becomes), &plain(&self.was));
        let kind = if self.becomes.is_none() { "add" } else { "update" };
        RolledFile { file_path: slashed(&self.path), relative_path: name, kind: kind.into(), patch, additions, deletions, kept: false }
    }

    fn write(&self) -> std::io::Result<()> {
        put(&self.path, self.becomes.as_deref())
    }

    fn put_back(&self) {
        if let Err(e) = put(&self.path, self.was.as_deref()) {
            eprintln!("[rollback] could not put back {}: {e}", self.path.display());
        }
    }
}

/// A file someone changed in the same place later: it stays as it is.
pub fn kept_file(directory: &Path, path: &Path) -> RolledFile {
    let name = shown(directory, path);
    RolledFile { file_path: slashed(path), relative_path: name, kind: "update".into(), patch: String::new(), additions: 0, deletions: 0, kept: true }
}

/// Works out the files without `changes`, given oldest first; a file is undone whole or listed second, as kept.
pub fn undo(changes: &[Change]) -> (Vec<Undo>, Vec<PathBuf>) {
    let mut files: Vec<(&Path, Vec<&Change>)> = Vec::new();
    for change in changes {
        match files.iter_mut().find(|(path, _)| same(path, &change.path)) {
            Some((_, list)) => list.push(change),
            None => files.push((&change.path, vec![change])),
        }
    }
    let (mut undone, mut kept) = (Vec::new(), Vec::new());
    for (path, list) in files {
        let was = match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => {
                kept.push(path.to_owned());
                continue;
            }
        };
        // Made by the agent and gone since: nothing is left of it
        if was.is_none() && list[0].kind == Kind::Add {
            continue;
        }
        let crlf = was.as_deref().map_or(list[list.len() - 1].crlf, |text| text.contains("\r\n"));
        let now = was.as_ref().map(|text| text.replace("\r\n", "\n"));
        match list.iter().rev().try_fold(now.clone(), |text, change| before(text, change)) {
            None => kept.push(path.to_owned()),
            Some(text) if text == now => {}
            Some(text) => undone.push(Undo {
                path: path.to_owned(),
                was,
                becomes: text.map(|text| if crlf { text.replace('\n', "\r\n") } else { text }),
            }),
        }
    }
    (undone, kept)
}

/// Writes all the files, or puts back those already written.
pub fn write(files: &[Undo]) -> Result<(), String> {
    for (done, file) in files.iter().enumerate() {
        if let Err(e) = file.write() {
            put_back(&files[..=done]);
            return Err(format!("cannot restore {}: {e}", file.path.display()));
        }
    }
    Ok(())
}

pub fn put_back(files: &[Undo]) {
    files.iter().for_each(Undo::put_back);
}

/// The file before one change; the outer `None` when it no longer has what the change left.
fn before(text: Option<String>, change: &Change) -> Option<Option<String>> {
    match change.kind {
        Kind::Add => unpatched(&text?, &change.patch)?.is_empty().then_some(None),
        Kind::Update => Some(Some(unpatched(&text?, &change.patch)?)),
        Kind::Delete => match text {
            None => Some(Some(unpatched("", &change.patch)?)),
            Some(_) => None,
        },
    }
}

/// A place a patch changed: its lines before and after, with their line ends.
#[derive(Default)]
struct Hunk {
    at: usize,
    old: Vec<String>,
    new: Vec<String>,
}

fn hunks(patch: &str) -> Option<Vec<Hunk>> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut last = ' ';
    for line in patch.split_inclusive('\n') {
        if let Some(range) = line.strip_prefix("@@ ") {
            let new = range.split_whitespace().find_map(|part| part.strip_prefix('+'))?;
            let at: usize = new.split(',').next()?.parse().ok()?;
            hunks.push(Hunk { at: at.saturating_sub(1), ..Hunk::default() });
            continue;
        }
        let Some(hunk) = hunks.last_mut() else { continue };
        let kind = line.chars().next()?;
        let text = &line[kind.len_utf8()..];
        match kind {
            '\\' => {
                let ends = [(&mut hunk.old, last != '+'), (&mut hunk.new, last != '-')];
                for (lines, _) in ends.into_iter().filter(|(_, touched)| *touched) {
                    let line = lines.last_mut()?;
                    line.truncate(line.trim_end_matches('\n').len());
                }
            }
            '-' => hunk.old.push(text.into()),
            '+' => hunk.new.push(text.into()),
            ' ' => {
                hunk.old.push(text.into());
                hunk.new.push(text.into());
            }
            _ => return None,
        }
        last = kind;
    }
    Some(hunks)
}

/// The text before `patch`: each place is looked for by its line number, then by being the only one with these lines.
fn unpatched(text: &str, patch: &str) -> Option<String> {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_owned).collect();
    for hunk in hunks(patch)?.into_iter().rev() {
        let len = hunk.new.len();
        let at = if len == 0 {
            lines.is_empty().then_some(0)?
        } else if lines.get(hunk.at..hunk.at + len) == Some(&hunk.new[..]) {
            hunk.at
        } else {
            let mut places = lines.windows(len).enumerate().filter(|(_, window)| *window == &hunk.new[..]);
            let (at, _) = places.next()?;
            places.next().is_none().then_some(at)?
        };
        lines.splice(at..at + len, hunk.old);
    }
    Some(lines.concat())
}

fn put(path: &Path, text: Option<&str>) -> std::io::Result<()> {
    let Some(text) = text else {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)
}

fn plain(text: &Option<String>) -> String {
    text.as_deref().unwrap_or_default().replace("\r\n", "\n")
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || same_file::is_same_file(a, b).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::changes::Before;
    use crate::tools::{edit, write};
    use serde_json::json;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("nabucode-undo-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn put(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }
        fn text(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.0.join(name)).ok()
        }
        /// Runs a real tool call and returns what it left in its metadata.
        fn call(&self, tool: &str, args: Value) -> Vec<Change> {
            let before = Before::take(&self.0, tool, &args).unwrap();
            if tool == "edit" { edit::run(&self.0, &args) } else { write::run(&self.0, &args) }.unwrap();
            before.files(&self.0).iter().map(|file| Change::read(file).unwrap()).collect()
        }
        fn undo(&self, changes: &[Change]) -> (Vec<Change>, usize) {
            let (files, kept) = undo(changes);
            super::write(&files).unwrap();
            (files.iter().map(Undo::change).collect(), kept.len())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const LONG: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16";

    #[test]
    fn a_chain_of_edits_goes_back_and_returns() {
        let folder = Folder::new("chain");
        let start = format!("\u{feff}{}", LONG.replace('\n', "\r\n"));
        folder.put("a.txt", &start);
        let mut changes = folder.call("edit", json!({"path": "a.txt", "edits": [{"old": "2\n3", "new": "two\nand\n3"}, {"old": "\n16", "new": "\n16\n17\n"}]}));
        changes.extend(folder.call("edit", json!({"path": "a.txt", "edits": [{"old": "two\n", "new": ""}]})));
        changes.extend(folder.call("write", json!({"path": "new/b.txt", "content": "fresh"})));
        changes.extend(folder.call("write", json!({"path": "a.txt", "content": "all\nnew\n"})));
        changes.extend(folder.call("edit", json!({"path": "new/b.txt", "edits": [{"old": "fresh", "new": "older\n"}]})));
        let end = folder.text("a.txt");

        let (back, kept) = folder.undo(&changes);
        assert_eq!((folder.text("a.txt"), folder.text("new/b.txt"), kept), (Some(start), None, 0));
        let (_, kept) = folder.undo(&back);
        assert_eq!((folder.text("a.txt"), folder.text("new/b.txt"), kept), (end, Some("older\n".into()), 0));
    }

    #[test]
    fn changes_of_others_stay_and_a_conflict_keeps_the_file() {
        let folder = Folder::new("others");
        folder.put("a.txt", LONG);
        folder.put("b.txt", "x\n");
        let mut changes = folder.call("edit", json!({"path": "a.txt", "edits": [{"old": "\n9\n", "new": "\nnine\n"}]}));
        changes.extend(folder.call("edit", json!({"path": "b.txt", "edits": [{"old": "x", "new": "y"}]})));
        folder.put("a.txt", &folder.text("a.txt").unwrap().replacen("1\n", "0\n0\n1\n", 1));
        folder.put("b.txt", "mine\n");
        let (files, kept) = undo(&changes);
        assert_eq!((files.len(), kept), (1, vec![folder.0.join("b.txt")]));
        let shown = files[0].file(&folder.0);
        assert_eq!((shown.relative_path.as_str(), shown.additions, shown.deletions), ("a.txt", 1, 1));
        assert!(shown.patch.contains("-9\n+nine\n"));
        super::write(&files).unwrap();
        assert_eq!(folder.text("a.txt").unwrap(), format!("0\n0\n{LONG}"));
        assert_eq!(folder.text("b.txt").unwrap(), "mine\n");
    }

    #[test]
    fn a_created_file_goes_only_as_the_agent_left_it() {
        let folder = Folder::new("created");
        let mut changes = folder.call("write", json!({"path": "a.txt", "content": "one\n"}));
        changes.extend(folder.call("write", json!({"path": "empty.txt", "content": ""})));
        changes.extend(folder.call("write", json!({"path": "gone.txt", "content": "x"})));
        folder.put("a.txt", "one\nmine\n");
        std::fs::remove_file(folder.0.join("gone.txt")).unwrap();
        let (_, kept) = folder.undo(&changes);
        assert_eq!((folder.text("a.txt"), folder.text("empty.txt"), kept), (Some("one\nmine\n".into()), None, 1));
    }

    #[test]
    fn repeated_lines_are_never_guessed() {
        let folder = Folder::new("guess");
        folder.put("a.txt", "a\n");
        let changes = folder.call("write", json!({"path": "a.txt", "content": "b\n"}));
        folder.put("a.txt", "0\nb\nb\n");
        assert_eq!(folder.undo(&changes).1, 1);
        assert_eq!(folder.text("a.txt").unwrap(), "0\nb\nb\n");
    }

    #[test]
    fn a_failed_write_puts_the_others_back() {
        let folder = Folder::new("failed");
        folder.put("a.txt", "a\n");
        folder.put("b.txt", "b\n");
        let mut changes = folder.call("write", json!({"path": "a.txt", "content": "A\n"}));
        changes.extend(folder.call("write", json!({"path": "b.txt", "content": "B\n"})));
        let (files, _) = undo(&changes);
        std::fs::remove_file(folder.0.join("b.txt")).unwrap();
        std::fs::create_dir(folder.0.join("b.txt")).unwrap();
        assert!(super::write(&files).is_err());
        assert_eq!(folder.text("a.txt").unwrap(), "A\n");
    }
}
