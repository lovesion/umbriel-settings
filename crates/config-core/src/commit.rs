//! Validating and writing a session's changes.
//!
//! Validation runs umbriel's own checker on a *candidate closure*: every changed file and every
//! file that includes one (transitively) gets a staged copy next to the original, with include
//! entries redirected to the staged copies. Staying in the same directory keeps every other
//! relative path (shaders, ICC profiles, unchanged includes) resolving exactly as before.

use crate::backend::{Diagnostic, Umbriel};
use crate::document::SourceDocument;
use crate::provenance::{expand_path, file_key};
use crate::session::{FileChange, Session};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::{Item, Value};

const STAGED_SUFFIX: &str = ".umbriel-settings-staged.toml";
const TEMP_SUFFIX: &str = ".umbriel-settings-tmp";

/// Staged copies on disk; they are removed when this is dropped.
pub struct Staging {
    pub root: PathBuf,
    /// staged copy -> original
    pub files: BTreeMap<PathBuf, PathBuf>,
}

impl Drop for Staging {
    fn drop(&mut self) {
        for staged in self.files.keys() {
            let _ = fs::remove_file(staged);
        }
    }
}

fn sibling(file: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    file.with_file_name(format!("{prefix}{name}{suffix}"))
}

pub fn stage(session: &Session) -> Result<Staging, String> {
    let closure = session.closure();
    let changed: BTreeSet<PathBuf> = session.changes().into_iter().map(|(file, _, _)| file).collect();
    let mut parents: BTreeMap<&Path, Vec<&Path>> = BTreeMap::new();
    for edge in &closure.edges {
        parents.entry(edge.child.as_path()).or_default().push(edge.parent.as_path());
    }
    let mut affected = changed.clone();
    let mut queue: Vec<PathBuf> = changed.into_iter().collect();
    while let Some(file) = queue.pop() {
        for parent in parents.get(file.as_path()).into_iter().flatten() {
            if affected.insert(parent.to_path_buf()) {
                queue.push(parent.to_path_buf());
            }
        }
    }
    // Every staged file of the root's closure is reachable from the root.
    affected.insert(session.root().to_path_buf());

    let staged_name = |file: &Path| sibling(file, ".", STAGED_SUFFIX);
    let mut staging = Staging { root: staged_name(session.root()), files: BTreeMap::new() };
    for file in &affected {
        let text = session.text(file).ok_or_else(|| format!("{} is not loaded", file.display()))?;
        let mut doc = SourceDocument::parse(text)?;
        let base = file.parent().ok_or_else(|| format!("{} has no parent", file.display()))?;
        redirect_includes(&mut doc, base, &|target| {
            let key = file_key(target);
            affected.contains(&key).then(|| staged_name(&key))
        })?;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let staged = staged_name(file);
        fs::write(&staged, doc.render()).map_err(|e| format!("{}: {e}", staged.display()))?;
        staging.files.insert(staged, file.clone());
    }
    Ok(staging)
}

fn redirect_includes(
    doc: &mut SourceDocument,
    base: &Path,
    redirect: &dyn Fn(&Path) -> Option<PathBuf>,
) -> Result<(), String> {
    let Some(include) = doc.doc.get_mut("include").and_then(Item::as_table_like_mut) else { return Ok(()) };
    let mut lists: Vec<&mut Item> = Vec::new();
    let (required, optional) = {
        let mut required = None;
        let mut optional = None;
        for (key, item) in include.iter_mut() {
            match key.get() {
                "files" => required = Some(item),
                "optional" => optional = item.as_table_like_mut().and_then(|t| t.get_mut("files")),
                _ => {}
            }
        }
        (required, optional)
    };
    lists.extend(required);
    lists.extend(optional);
    for list in lists {
        let Some(array) = list.as_array_mut() else { continue };
        for entry in array.iter_mut() {
            let Some(raw) = entry.as_str() else { continue };
            if let Some(staged) = redirect(&expand_path(raw, base)?) {
                let decor = entry.decor().clone();
                *entry = Value::from(staged.to_string_lossy().into_owned());
                *entry.decor_mut() = decor;
            }
        }
    }
    Ok(())
}

/// Diagnostics of the staged config, with staged file names mapped back to the originals.
/// `new` holds those that the config on disk does not already have.
pub struct Validation {
    pub all: Vec<Diagnostic>,
    pub new: Vec<Diagnostic>,
}

impl Validation {
    pub fn blocks_saving(&self) -> bool {
        !self.new.is_empty()
    }
}

pub fn validate(backend: &dyn Umbriel, session: &Session, staging: &Staging) -> Result<Validation, String> {
    let rename = |text: &str| {
        staging.files.iter().fold(text.to_owned(), |text, (staged, original)| {
            text.replace(&*staged.to_string_lossy(), &original.to_string_lossy())
        })
    };
    let all: Vec<Diagnostic> = backend
        .validate(&staging.root)?
        .into_iter()
        .map(|mut d| {
            d.message = rename(&d.message);
            d.file = d.file.as_deref().map(rename);
            d
        })
        .collect();
    let mut baseline: Vec<(String, String)> = if session.original_text(session.root()).is_some() {
        backend.validate(session.root())?.into_iter().map(|d| (d.severity, d.message)).collect()
    } else {
        Vec::new()
    };
    // Line numbers move with every edit, so an existing diagnostic is matched by its text.
    let new = all
        .iter()
        .filter(|d| {
            match baseline.iter().position(|(s, m)| *s == d.severity && *m == d.message) {
                Some(i) => {
                    baseline.swap_remove(i);
                    false
                }
                None => true,
            }
        })
        .cloned()
        .collect();
    Ok(Validation { all, new })
}

/// Writes every changed file: refuses if any changed on disk since it was loaded, keeps a
/// `.bak` of each replaced file, and replaces each one atomically. Included files are written
/// before the root, so umbriel never reloads a root that refers to content not yet written.
pub fn write(session: &mut Session) -> Result<Vec<PathBuf>, String> {
    let mut changes: Vec<(PathBuf, FileChange, String)> =
        session.changes().into_iter().map(|(f, c, t)| (f, c, t.to_owned())).collect();
    for (file, change, _) in &changes {
        let on_disk = fs::read_to_string(file).ok();
        let expected = match change {
            FileChange::Created => None,
            FileChange::Modified => session.original_text(file).map(str::to_owned),
        };
        if on_disk != expected {
            return Err(format!("{} changed on disk after it was loaded; reload before saving", file.display()));
        }
    }
    let root = session.root().to_path_buf();
    changes.sort_by_key(|(file, _, _)| *file == root);
    let mut written = Vec::new();
    for (file, change, text) in &changes {
        let dir = file.parent().ok_or_else(|| format!("{} has no parent", file.display()))?;
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let temp = sibling(file, ".", TEMP_SUFFIX);
        fs::write(&temp, text).map_err(|e| format!("{}: {e}", temp.display()))?;
        if *change == FileChange::Modified {
            let permissions = fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?.permissions();
            fs::set_permissions(&temp, permissions).map_err(|e| format!("{}: {e}", temp.display()))?;
            let backup = sibling(file, "", ".bak");
            fs::copy(file, &backup).map_err(|e| format!("{}: {e}", backup.display()))?;
        }
        fs::rename(&temp, file).map_err(|e| format!("{}: {e}", file.display()))?;
        written.push(file.clone());
    }
    session.mark_saved();
    Ok(written)
}
