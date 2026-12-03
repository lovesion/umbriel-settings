use crate::document::SourceDocument;
use crate::{format_path, KeySegment};
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use toml_edit::{Array, Item, TableLike, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub file: PathBuf,
    pub key_path_in_file: Vec<KeySegment>,
}

/// One `[include]` entry that resolved to an existing file.
#[derive(Clone, Debug)]
pub struct IncludeEdge {
    pub parent: PathBuf,
    pub raw: String,
    pub child: PathBuf,
}

#[derive(Debug)]
pub struct Closure {
    pub root: PathBuf,
    /// Discovery order (root first), including missing references, as in loadedFiles.
    pub files: Vec<PathBuf>,
    pub warnings: Vec<String>,
    /// Declaration diagnostics which config_merge reports while still returning the merge.
    pub errors: Vec<String>,
    pub leaves: BTreeMap<String, Origin>,
    /// Merged value of every leaf in `leaves`.
    pub values: BTreeMap<String, Value>,
    /// Entry origins survive even for a [[rule]] with no fields.
    pub entries: BTreeMap<String, Origin>,
    /// The merged path of every key in `leaves` and `entries`.
    pub segments: BTreeMap<String, Vec<KeySegment>>,
    pub edges: Vec<IncludeEdge>,
    pub documents: BTreeMap<PathBuf, SourceDocument>,
}

/// Returns `Ok(None)` when the file does not exist.
pub type Reader<'a> = dyn Fn(&Path) -> Result<Option<String>, String> + 'a;

pub fn read_disk(path: &Path) -> Result<Option<String>, String> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => fs::read_to_string(path).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Ok(_) => Err(format!("{}: not a regular file", path.display())),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The identity umbriel uses for a config file (config_merge.cpp:34-38).
pub fn file_key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| lexical(path))
}

type Fields = BTreeMap<String, Node>;

enum Node {
    Table(Fields),
    Records(Vec<(Origin, Fields)>),
    Leaf(Origin, Value),
}

fn local_fields(table: &dyn TableLike, file: &Path, path: &mut Vec<KeySegment>) -> Fields {
    let mut fields = Fields::new();
    for (key, item) in table.iter() {
        if path.is_empty() && key == "include" {
            continue;
        }
        path.push(key.into());
        fields.insert(key.to_owned(), local_node(item, file, path));
        path.pop();
    }
    fields
}

fn local_node(item: &Item, file: &Path, path: &mut Vec<KeySegment>) -> Node {
    let origin = |segments: &[KeySegment]| Origin { file: file.to_path_buf(), key_path_in_file: segments.to_vec() };
    if let Some(table) = item.as_table_like() {
        return Node::Table(local_fields(table, file, path));
    }
    // config_merge.cpp:391-420 tests shape, so [{...}] and [[...]] must agree.
    let count = if let Some(aot) = item.as_array_of_tables() {
        aot.len()
    } else if let Some(array) = item.as_array() {
        if !array.iter().all(|v| v.is_inline_table()) {
            return Node::Leaf(origin(path), Value::Array(array.clone()));
        }
        array.len()
    } else {
        let value = item.as_value().cloned().expect("tables and arrays were handled above");
        return Node::Leaf(origin(path), value);
    };
    if count == 0 {
        return Node::Leaf(origin(path), Value::Array(Array::new()));
    }
    let mut rows = Vec::with_capacity(count);
    for i in 0..count {
        let table = item[i].as_table_like().expect("checked all array members are tables");
        path.push(KeySegment::Index(i));
        rows.push((origin(path), local_fields(table, file, path)));
        path.pop();
    }
    Node::Records(rows)
}

fn merge(base: &mut Fields, overlay: Fields) {
    for (key, incoming) in overlay {
        match base.entry(key) {
            Entry::Vacant(slot) => {
                slot.insert(incoming);
            }
            Entry::Occupied(mut slot) => match (slot.get_mut(), incoming) {
                (Node::Table(old), Node::Table(new)) => merge(old, new),
                (Node::Records(old), Node::Records(new)) => old.extend(new),
                (old, new) => *old = new,
            },
        }
    }
}

fn collect(fields: Fields, path: &mut Vec<KeySegment>, output: &mut Closure) {
    for (key, node) in fields {
        path.push(KeySegment::Key(key));
        match node {
            Node::Leaf(origin, value) => {
                let name = format_path(path);
                output.values.insert(name.clone(), value);
                output.segments.insert(name.clone(), path.clone());
                output.leaves.insert(name, origin);
            }
            Node::Table(fields) => collect(fields, path, output),
            Node::Records(rows) => {
                for (index, (origin, fields)) in rows.into_iter().enumerate() {
                    path.push(KeySegment::Index(index));
                    output.segments.insert(format_path(path), path.clone());
                    output.entries.insert(format_path(path), origin);
                    collect(fields, path, output);
                    path.pop();
                }
            }
        }
        path.pop();
    }
}

fn checked_table<'a>(item: &'a Item, name: &str, allowed: &[&str]) -> Result<&'a dyn TableLike, String> {
    let table = item.as_table_like().ok_or_else(|| format!("{name} must be a table"))?;
    for (key, _) in table.iter() {
        if !allowed.contains(&key) {
            return Err(format!("unknown key {name}.{key}"));
        }
    }
    Ok(table)
}

fn include_files(table: &dyn TableLike, label: &str) -> Result<Vec<String>, String> {
    let Some(item) = table.get("files") else { return Ok(Vec::new()) };
    let array = item.as_array().ok_or_else(|| format!("{label}.files must be an array of strings"))?;
    array
        .iter()
        .map(|v| v.as_str().map(str::to_owned).ok_or_else(|| format!("{label}.files entries must be strings")))
        .collect()
}

/// `(raw path, optional)` in merge order: required files first, then optional ones.
pub fn includes(doc: &SourceDocument) -> Result<Vec<(String, bool)>, String> {
    let Some(item) = doc.doc.get("include") else { return Ok(Vec::new()) };
    let table = checked_table(item, "include", &["files", "optional"])?;
    let mut paths: Vec<_> = include_files(table, "include")?.into_iter().map(|p| (p, false)).collect();
    if let Some(item) = table.get("optional") {
        let optional = checked_table(item, "include.optional", &["files"])?;
        paths.extend(include_files(optional, "include.optional")?.into_iter().map(|p| (p, true)));
    }
    Ok(paths)
}

// config_merge.cpp:108-173 expands variables once, including an undefined variable to "".
fn expand_vars(mut rest: &str) -> Result<String, String> {
    let mut text = String::new();
    while let Some(dollar) = rest.find('$') {
        text.push_str(&rest[..dollar]);
        rest = &rest[dollar + 1..];
        let variable = if let Some(braced) = rest.strip_prefix('{') {
            braced.split_once('}')
        } else if rest.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic()) {
            let end = rest.find(|c: char| c != '_' && !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
            Some(rest.split_at(end))
        } else {
            None
        };
        if let Some((name, tail)) = variable {
            rest = tail;
            match env::var(name) {
                Ok(value) => text.push_str(&value),
                Err(env::VarError::NotPresent) => {}
                Err(e) => return Err(format!("environment variable {name:?}: {e}")),
            }
        } else {
            text.push('$');
        }
    }
    text.push_str(rest);
    Ok(text)
}

fn lexical(path: &Path) -> PathBuf {
    // All callers pass absolute paths, so ".." cannot escape their root.
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(part.as_os_str()),
        }
    }
    out
}

/// Resolves one include entry declared by a file in `base` (config_merge.cpp:331-337).
pub fn expand_path(raw: &str, base: &Path) -> Result<PathBuf, String> {
    let expanded = expand_vars(raw)?;
    let mut path = PathBuf::from(&expanded);
    if expanded == "~" || expanded.starts_with("~/") {
        if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
            path = PathBuf::from(home);
            if let Some(tail) = expanded.strip_prefix("~/") {
                path.push(tail);
            }
        }
    }
    Ok(lexical(&base.join(path)))
}

struct Loader<'a> {
    read: &'a Reader<'a>,
    visited: BTreeSet<PathBuf>,
    files: Vec<PathBuf>,
    warnings: Vec<String>,
    errors: Vec<String>,
    edges: Vec<IncludeEdge>,
    documents: BTreeMap<PathBuf, SourceDocument>,
    presets: BTreeMap<String, PathBuf>,
    pools: BTreeMap<String, PathBuf>,
}

impl Loader<'_> {
    fn load(&mut self, path: &Path, source: String) -> Result<Fields, String> {
        let key = file_key(path);
        if !self.visited.insert(key.clone()) {
            self.warnings.push(format!("include cycle or duplicate skipped: {}", key.display()));
            return Ok(Fields::new());
        }
        self.files.push(key.clone());
        let doc = SourceDocument::parse(&source).map_err(|e| format!("{}: {e}", path.display()))?;
        let paths = includes(&doc).map_err(|e| format!("{}: {e}", path.display()))?;
        let base = path.parent().ok_or_else(|| format!("{} has no parent", path.display()))?;
        let mut merged = Fields::new();

        // config_merge.cpp:309-368 merges a complete child result per edge. Flattening
        // the visit order would change the meaning of [] inside a sibling subtree.
        for (raw, optional) in paths {
            let target = expand_path(&raw, base)?;
            match (self.read)(&target)? {
                Some(text) => {
                    self.edges.push(IncludeEdge { parent: key.clone(), raw, child: file_key(&target) });
                    let child = self.load(&target, text)?;
                    merge(&mut merged, child);
                }
                None => {
                    self.files.push(target.clone());
                    if !optional {
                        self.warnings.push(format!("include not found: {} (from {})", target.display(), path.display()));
                    }
                }
            }
        }
        // config_merge.cpp:268-302 records effect declarations in merge order.
        if let Some(effects) = doc.doc.get("effects").and_then(Item::as_table_like) {
            for (kind, names) in [("preset", &mut self.presets), ("pool", &mut self.pools)] {
                if let Some(table) = effects.get(kind).and_then(Item::as_table_like) {
                    for (name, _) in table.iter() {
                        if let Some(first) = names.get(name) {
                            self.errors.push(format!("effects.{kind}.{name} declared in {} and {}", first.display(), key.display()));
                        } else {
                            names.insert(name.to_owned(), key.clone());
                        }
                    }
                }
            }
        }
        merge(&mut merged, local_fields(doc.doc.as_table(), &key, &mut Vec::new()));
        self.documents.insert(key, doc);
        Ok(merged)
    }
}

pub fn load_closure(root: &Path) -> Result<Closure, String> {
    load_closure_with(root, &read_disk)
}

/// Loads the include closure of `root`, reading every file through `read`.
pub fn load_closure_with(root: &Path, read: &Reader) -> Result<Closure, String> {
    let path = env::current_dir().map_err(|e| e.to_string())?.join(root);
    let source = read(&path)?.ok_or_else(|| format!("{}: not found", path.display()))?;
    let mut loader = Loader {
        read,
        visited: BTreeSet::new(),
        files: Vec::new(),
        warnings: Vec::new(),
        errors: Vec::new(),
        edges: Vec::new(),
        documents: BTreeMap::new(),
        presets: BTreeMap::new(),
        pools: BTreeMap::new(),
    };
    let mut merged = loader.load(&path, source)?;
    // config_merge.cpp:435-451 gives a preset precedence over a pool of the same name.
    for name in loader.pools.keys().filter(|n| loader.presets.contains_key(*n)) {
        loader.warnings.push(format!("ignoring effects.pool.{name} (preset with this name declared)"));
        if let Some(Node::Table(effects)) = merged.get_mut("effects") {
            if let Some(Node::Table(pools)) = effects.get_mut("pool") {
                pools.remove(name);
            }
        }
    }
    // Includes are not merged; the root's own list is shown and edited like a setting.
    if let Some(include) = loader.documents.get(&loader.files[0]).and_then(|d| d.doc.get("include")) {
        let node = local_node(include, &loader.files[0], &mut vec![KeySegment::Key("include".into())]);
        merged.insert("include".into(), node);
    }
    let mut output = Closure {
        root: loader.files[0].clone(),
        files: loader.files,
        warnings: loader.warnings,
        errors: loader.errors,
        leaves: BTreeMap::new(),
        values: BTreeMap::new(),
        entries: BTreeMap::new(),
        segments: BTreeMap::new(),
        edges: loader.edges,
        documents: loader.documents,
    };
    collect(merged, &mut Vec::new(), &mut output);
    Ok(output)
}
