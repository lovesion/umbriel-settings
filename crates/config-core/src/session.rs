//! An editing session over one config root and its include closure.
//!
//! Every edit is applied to the in-memory text of the file that owns the edited key, then the
//! closure is recomputed from those texts. Disk is only touched by `commit`.

use crate::document::SourceDocument;
use crate::edit::{append_table_array_entry, plan_write, remove_value, set_value, WriteValue};
use crate::provenance::{file_key, load_closure_with, read_disk, Closure};
use crate::{format_path, KeySegment};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use toml_edit::{Table, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChange {
    Created,
    Modified,
}

pub struct Session {
    root: PathBuf,
    /// Text of a root that did not exist on disk when the session opened.
    initial: String,
    /// Disk text as loaded; `None` for a root that did not exist yet.
    original: BTreeMap<PathBuf, Option<String>>,
    texts: BTreeMap<PathBuf, String>,
    closure: Closure,
}

impl Session {
    /// Opens `root`. If it does not exist, the session starts from `initial` (not yet on disk).
    pub fn open(root: &Path, initial: &str) -> Result<Self, String> {
        let root = file_key(&env::current_dir().map_err(|e| e.to_string())?.join(root));
        let mut original = BTreeMap::new();
        let mut texts = BTreeMap::new();
        match read_disk(&root)? {
            Some(text) => {
                original.insert(root.clone(), Some(text.clone()));
                texts.insert(root.clone(), text);
            }
            None => {
                original.insert(root.clone(), None);
                texts.insert(root.clone(), initial.to_owned());
            }
        }
        let closure = load(&root, &texts)?;
        let mut session = Session { root, initial: initial.to_owned(), original, texts, closure };
        session.remember_loaded();
        Ok(session)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn closure(&self) -> &Closure {
        &self.closure
    }

    pub fn value(&self, path: &[KeySegment]) -> Option<&Value> {
        self.closure.values.get(&format_path(path))
    }

    /// Sets `path`, in the file that currently declares it when that file is writable. The root
    /// merges last, so a value from a read-only include (such as the packaged default config)
    /// is overridden by writing the root instead.
    pub fn set(&mut self, path: &[KeySegment], value: Value) -> Result<(), String> {
        let target = plan_write(&self.closure, path, value)?;
        let WriteValue::Set(value) = target.value else { unreachable!("plan_write keeps Set") };
        let (file, local) = if target.file == self.root || writable(&target.file) {
            (target.file, target.key_path_in_file)
        } else if path.iter().any(|s| matches!(s, KeySegment::Index(_))) {
            return Err(format!("{}: declared in read-only {}", format_path(path), target.file.display()));
        } else {
            (self.root.clone(), path.to_vec())
        };
        self.edit(&file, |doc| set_value(doc, &local, value))
    }

    /// Appends a `[[name]]` entry to the root file.
    pub fn append(&mut self, collection: &[KeySegment], entry: Table) -> Result<(), String> {
        let [KeySegment::Key(name)] = collection else {
            return Err(format!("{}: only top-level collections can be appended to", format_path(collection)));
        };
        let root = self.root.clone();
        self.edit(&root, |doc| append_table_array_entry(doc, name, entry))
    }

    /// Removes whatever the merged config holds at `path` (a leaf, a table, a rule entry or a
    /// whole collection) from every file that contributes to it. Earlier files' values that the
    /// removed declarations were shadowing become effective again.
    pub fn remove(&mut self, path: &[KeySegment]) -> Result<(), String> {
        let name = format_path(path);
        let under = |key: &str| key == name || key.starts_with(&format!("{name}.")) || key.starts_with(&format!("{name}["));
        let mut targets: BTreeSet<(PathBuf, Vec<KeySegment>)> = BTreeSet::new();
        for (key, origin) in self.closure.leaves.iter().chain(self.closure.entries.iter()) {
            if under(key) && (origin.file == self.root || writable(&origin.file)) {
                // Merging renumbers indices but never changes depth.
                let local = origin.key_path_in_file[..path.len()].to_vec();
                targets.insert((origin.file.clone(), local));
            }
        }
        if targets.is_empty() {
            return Err(format!("{name}: not set in a writable file"));
        }
        // Remove higher indices first so earlier removals do not shift later ones.
        for (file, local) in targets.into_iter().rev() {
            self.edit(&file, |doc| {
                remove_value(doc, &local)?;
                prune_empty_tables(doc, &local[..local.len() - 1]);
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Files whose in-memory text differs from disk, with their new text.
    pub fn changes(&self) -> Vec<(PathBuf, FileChange, &str)> {
        self.texts
            .iter()
            .filter_map(|(file, text)| match self.original.get(file) {
                Some(Some(old)) if old == text => None,
                Some(None) => Some((file.clone(), FileChange::Created, text.as_str())),
                _ => Some((file.clone(), FileChange::Modified, text.as_str())),
            })
            .collect()
    }

    pub fn is_dirty(&self) -> bool {
        !self.changes().is_empty()
    }

    pub fn original_text(&self, file: &Path) -> Option<&str> {
        self.original.get(file).and_then(|t| t.as_deref())
    }

    pub fn text(&self, file: &Path) -> Option<&str> {
        self.texts.get(file).map(String::as_str)
    }

    /// Drops all edits and re-reads every file from disk.
    pub fn revert(&mut self) -> Result<(), String> {
        *self = Session::open(&self.root.clone(), &self.initial.clone())?;
        Ok(())
    }

    /// After a successful commit, the written texts become the new baseline.
    pub fn mark_saved(&mut self) {
        for (file, text) in &self.texts {
            self.original.insert(file.clone(), Some(text.clone()));
        }
    }

    fn edit(
        &mut self,
        file: &Path,
        apply: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), String>,
    ) -> Result<(), String> {
        let text = self.texts.get(file).ok_or_else(|| format!("{} is not loaded", file.display()))?;
        let mut doc = SourceDocument::parse(text)?;
        apply(&mut doc.doc)?;
        let new_text = doc.render();
        let old_text = self.texts.insert(file.to_path_buf(), new_text).expect("checked above");
        match load(&self.root, &self.texts) {
            Ok(closure) => {
                self.closure = closure;
                self.remember_loaded();
                Ok(())
            }
            Err(e) => {
                self.texts.insert(file.to_path_buf(), old_text);
                Err(e)
            }
        }
    }

    /// Records the disk text of files that entered the closure, so `changes` can compare them.
    fn remember_loaded(&mut self) {
        for file in self.closure.documents.keys() {
            if !self.original.contains_key(file) {
                let text = read_disk(file).ok().flatten();
                if let Some(text) = &text {
                    self.texts.insert(file.clone(), text.clone());
                }
                self.original.insert(file.clone(), text);
            }
        }
    }
}

fn writable(file: &Path) -> bool {
    OpenOptions::new().append(true).open(file).is_ok()
}

fn load(root: &Path, texts: &BTreeMap<PathBuf, String>) -> Result<Closure, String> {
    load_closure_with(root, &|path: &Path| match texts.get(&file_key(path)) {
        Some(text) => Ok(Some(text.clone())),
        None => read_disk(path),
    })
}

/// Removes `path` and its ancestors while they are tables left empty by a removal.
fn prune_empty_tables(doc: &mut toml_edit::DocumentMut, path: &[KeySegment]) {
    for len in (1..=path.len()).rev() {
        let prefix = &path[..len];
        let empty = prefix
            .iter()
            .try_fold(doc.as_item(), |item, segment| match segment {
                KeySegment::Key(k) => item.get(k.as_str()),
                KeySegment::Index(i) => item.get(*i),
            })
            .and_then(|item| item.as_table_like())
            .is_some_and(|t| t.is_empty());
        // Entries of a [[collection]] are positional; an empty one is still a rule.
        if !empty || matches!(prefix.last(), Some(KeySegment::Index(_))) {
            return;
        }
        if remove_value(doc, prefix).is_err() {
            return;
        }
    }
}
