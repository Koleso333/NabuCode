use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::store::{Doc, Store};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;

const INDEX: &str = "index.json";
const META: &str = "meta.json";

/// An archived session as the index lists it; its zip carries the same as `meta.json`.
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub directory: String,
    pub updated: u64,
    /// The zip's name in the archive folder.
    pub zip: String,
}

/// Archived sessions: a zip per session with its subagents' sessions and attachments, and an index next to them.
pub struct Archive {
    dir: PathBuf,
    index: Mutex<Vec<Entry>>,
}

impl Archive {
    pub fn load(dir: PathBuf) -> Self {
        let index = read_index(&dir).unwrap_or_else(|| {
            let index = rebuild(&dir);
            if !index.is_empty()
                && let Err(e) = write_index(&dir, &index)
            {
                eprintln!("[archive] could not write the index: {e}");
            }
            index
        });
        Self { dir, index: Mutex::new(index) }
    }

    /// Packs the files, named as in the sessions folder, into the entry's zip and lists it.
    pub fn pack(&self, mut entry: Entry, docs: &[Doc], files: &[(String, PathBuf)]) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        entry.zip = format!("{}.zip", entry.id);
        let path = self.dir.join(&entry.zip);
        let tmp = path.with_extension("zip.tmp");
        let mut index = self.index.lock().unwrap();
        if path.exists() || index.iter().any(|e| e.id == entry.id) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "archive already exists"));
        }
        if let Err(error) = write_zip(&tmp, &entry, docs, files).and_then(|_| std::fs::rename(&tmp, &path)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(error);
        }
        let mut next = index.clone();
        next.push(entry);
        if let Err(error) = write_index(&self.dir, &next) {
            std::fs::remove_file(path)?;
            return Err(error);
        }
        *index = next;
        Ok(())
    }

    /// Unpacks the archived session into the sessions folder; returns the ids of the sessions it held.
    pub fn unpack(&self, id: &str, store: &Store) -> io::Result<Vec<Doc>> {
        let zip = self.zip_of(id).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("no archived session {id}")))?;
        let mut zip = zip::ZipArchive::new(File::open(self.dir.join(zip))?).map_err(io::Error::other)?;
        let mut ids = Vec::new();
        let mut written = Vec::new();
        let unpack = (|| -> io::Result<Vec<Doc>> {
            for i in 0..zip.len() {
                let mut item = zip.by_index(i).map_err(io::Error::other)?;
                let Some(name) = item.enclosed_name().filter(|name| name != Path::new(META)) else {
                    continue;
                };
                if item.is_dir() {
                    continue;
                }
                let path = store.dir().join(&name);
                std::fs::create_dir_all(path.parent().unwrap_or(store.dir()))?;
                let mut output = File::create_new(&path)?;
                written.push(path);
                io::copy(&mut item, &mut output)?;
                if name.parent() == Some(Path::new("")) && name.extension().is_some_and(|e| e == "json") {
                    ids.extend(name.file_stem().map(|s| s.to_string_lossy().into_owned()));
                }
            }
            drop(zip);
            if !ids.iter().any(|key| key == id) {
                return Err(io::Error::other("Archive has no root session"));
            }
            let mut docs = Vec::new();
            for key in ids {
                let doc = store.load_one(&key).map_err(io::Error::other)?;
                if doc.session.id != key {
                    return Err(io::Error::other("Archive session ID mismatch"));
                }
                docs.push(doc);
            }
            self.forget(id)?;
            Ok(docs)
        })();
        if unpack.is_err() {
            for path in written { let _ = std::fs::remove_file(path); }
        }
        unpack
    }

    pub fn forget(&self, id: &str) -> io::Result<()> {
        let mut index = self.index.lock().unwrap();
        let Some(at) = index.iter().position(|entry| entry.id == id) else { return Ok(()) };
        let mut next = index.clone();
        let path = self.dir.join(next.remove(at).zip);
        let retired = path.with_extension("zip.removed");
        std::fs::rename(&path, &retired)?;
        if let Err(error) = write_index(&self.dir, &next) {
            std::fs::rename(retired, path)?;
            return Err(error);
        }
        *index = next;
        if let Err(error) = std::fs::remove_file(retired) {
            eprintln!("[archive] could not clean up {id}: {error}");
        }
        Ok(())
    }

    fn zip_of(&self, id: &str) -> Option<String> {
        self.index.lock().unwrap().iter().find(|e| e.id == id).map(|e| e.zip.clone())
    }
}

fn write_zip(path: &Path, entry: &Entry, docs: &[Doc], files: &[(String, PathBuf)]) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new(File::create(path)?);
    let options = SimpleFileOptions::default();
    zip.start_file(META, options).map_err(io::Error::other)?;
    zip.write_all(&serde_json::to_vec_pretty(entry).expect("serializable"))?;
    for doc in docs {
        zip.start_file(format!("{}.json", doc.session.id), options).map_err(io::Error::other)?;
        serde_json::to_writer(&mut zip, doc).map_err(io::Error::other)?;
    }
    for (name, file) in files {
        zip.start_file(name.as_str(), options).map_err(io::Error::other)?;
        io::copy(&mut File::open(file)?, &mut zip)?;
    }
    zip.finish().map_err(io::Error::other)?;
    Ok(())
}

fn read_index(dir: &Path) -> Option<Vec<Entry>> {
    serde_json::from_slice(&std::fs::read(dir.join(INDEX)).ok()?).ok()
}

fn write_index(dir: &Path, index: &[Entry]) -> io::Result<()> {
    let tmp = dir.join(format!("{INDEX}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(index).expect("serializable"))?;
    std::fs::rename(tmp, dir.join(INDEX))
}

/// The index read back from the zips' own metadata, when it is lost or broken.
fn rebuild(dir: &Path) -> Vec<Entry> {
    let Ok(items) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    items
        .flatten()
        .map(|item| item.path())
        .filter(|path| path.extension().is_some_and(|e| e == "zip"))
        .filter_map(|path| match meta(&path) {
            Ok(entry) => Some(entry),
            Err(e) => {
                eprintln!("[archive] skipping {}: {e}", path.display());
                None
            }
        })
        .collect()
}

fn meta(path: &Path) -> Result<Entry, String> {
    let mut zip = zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut entry: Entry = serde_json::from_reader(zip.by_name(META).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    entry.zip = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(entry)
}
