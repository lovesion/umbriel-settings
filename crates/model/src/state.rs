//! What both interfaces show: the edit session plus the option list, page layout and actions.

use crate::catalog::{load_actions, Action, SchemaIndex};
use crate::i18n::trf;
use crate::meta::{GroupKind, Item, Meta};
use crate::values::{display_name, initial_value, json_to_toml, literal};
use std::collections::BTreeSet;
use std::path::PathBuf;
use toml_edit::Value;
use umbriel_config_core::backend::{config_roots, initial_user_config, Cli};
use umbriel_config_core::schema::{OptionEntry, PathTemplate};
use umbriel_config_core::session::Session;
use umbriel_config_core::{format_path, KeySegment};

pub struct State {
    pub session: Session,
    pub schema: SchemaIndex,
    pub meta: Meta,
    pub actions: Vec<Action>,
    pub backend: Option<Cli>,
}

/// What a row shows for a concrete path.
pub struct Current {
    pub value: Option<Value>,
    /// The file that sets it, when that is not the root.
    pub from_include: Option<String>,
    pub is_set: bool,
}

impl State {
    /// Opens `config`, or the user's configuration when none is given. A problem reading the
    /// live option list is reported on stderr; the bundled list is used instead.
    pub fn open(config: Option<PathBuf>) -> Result<State, String> {
        let backend = Cli::find();
        let (schema, problem) = SchemaIndex::load(backend.as_ref());
        if let Some(problem) = problem {
            eprintln!("umbriel config schema: {problem}");
        }
        let meta = Meta::load()?;
        let (root, initial) = match config {
            Some(path) => (path, String::new()),
            None => {
                let roots = config_roots(backend.as_ref().map(|b| b.program()));
                let inherited = roots.active.filter(|active| *active != roots.user);
                (roots.user, initial_user_config(inherited.as_deref()))
            }
        };
        let session = Session::open(&root, &initial)?;
        Ok(State { session, schema, meta, actions: load_actions(), backend })
    }

    pub fn current(&self, path: &[KeySegment]) -> Current {
        let key = format_path(path);
        let closure = self.session.closure();
        let origin = closure.leaves.get(&key);
        let from_include = origin.filter(|o| o.file != self.session.root()).map(|o| display_name(&o.file));
        let value = closure
            .values
            .get(&key)
            .cloned()
            .or_else(|| self.schema.find(path).and_then(|e| e.default.as_ref()).and_then(json_to_toml));
        Current { value, from_include, is_set: origin.is_some() }
    }

    /// Concrete leaves currently in the merged config, with their structured paths.
    pub fn leaves(&self) -> Vec<Vec<KeySegment>> {
        let closure = self.session.closure();
        closure.leaves.keys().filter_map(|k| closure.segments.get(k).cloned()).collect()
    }

    /// Instances (`output.<name>`) or entries (`window_rule[]`) of a collection, in config order.
    pub fn members(&self, kind: GroupKind, anchor: &PathTemplate) -> Vec<Vec<KeySegment>> {
        let closure = self.session.closure();
        if kind == GroupKind::Records {
            let mut entries: Vec<Vec<KeySegment>> =
                closure.entries.keys().filter_map(|k| closure.segments.get(k)).filter(|p| anchor.matches(p)).cloned().collect();
            entries.sort_by_key(|p| match p.last() {
                Some(KeySegment::Index(i)) => *i,
                _ => 0,
            });
            entries
        } else {
            let mut seen = BTreeSet::new();
            closure
                .leaves
                .keys()
                .filter_map(|k| closure.segments.get(k))
                .filter(|p| anchor.matches_prefix(p))
                .map(|p| p[..anchor.len()].to_vec())
                .filter(|p| seen.insert(format_path(p)))
                .collect()
        }
    }

    /// A name for a collection member: its key, or what a rule matches.
    pub fn member_title(&self, kind: GroupKind, member: &[KeySegment], index: usize) -> String {
        if kind != GroupKind::Records {
            return match member.last() {
                Some(KeySegment::Key(name)) => name.clone(),
                _ => format_path(member),
            };
        }
        let values = &self.session.closure().values;
        let base = format_path(member);
        for key in ["name", "match.app_id", "match.title", "match.namespace", "match.sandbox_engine", "index"] {
            if let Some(v) = values.get(&format!("{base}.{key}")) {
                return match v {
                    Value::String(s) => s.value().clone(),
                    other => literal(other),
                };
            }
        }
        trf("Entry {}", &[&(index + 1).to_string()])
    }

    /// The file a member is defined in, when that is not the root.
    pub fn member_origin(&self, member: &[KeySegment]) -> Option<String> {
        let closure = self.session.closure();
        let key = format_path(member);
        let prefix = format!("{key}.");
        let origin = closure.entries.get(&key).or_else(|| closure.leaves.iter().find(|(k, _)| k.starts_with(&prefix)).map(|(_, o)| o))?;
        (origin.file != self.session.root()).then(|| display_name(&origin.file))
    }

    /// The settings of `items` that `member` does not have yet, with their paths. A path with
    /// an empty key still needs a name (global shortcut IDs can always get another one).
    pub fn missing_items<'a>(&self, member: &[KeySegment], items: &'a [(String, Item)]) -> Vec<(&'a str, &'a Item, Vec<KeySegment>)> {
        let existing: BTreeSet<String> = self.leaves().iter().filter(|l| l.starts_with(member)).map(|l| format_path(l)).collect();
        items
            .iter()
            .filter_map(|(section, item)| {
                let path = PathTemplate::parse(&item.path).ok()?.instantiate(member);
                let open_ended = path.iter().skip(member.len()).any(|s| matches!(s, KeySegment::Key(k) if k.is_empty()));
                (open_ended || !existing.contains(&format_path(&path))).then_some((section.as_str(), item, path))
            })
            .collect()
    }

    /// The edits that create instance `name` of `anchor`. A table without keys does not show up
    /// in the merged config, so it starts with settings: all of them for small definitions (a
    /// spring needs both of its fields), else the first.
    pub fn new_instance(&self, anchor: &str, name: &str, items: &[(String, Item)]) -> Vec<(Vec<KeySegment>, Value)> {
        let Ok(template) = PathTemplate::parse(anchor) else { return Vec::new() };
        let prefix = named(template.instantiate(&[]), name);
        let take = if items.len() <= 3 { items.len() } else { 1 };
        items
            .iter()
            .take(take)
            .filter_map(|(_, item)| {
                let entry = self.schema.get(&item.path)?;
                let path = PathTemplate::parse(&item.path).ok()?.instantiate(&prefix);
                let complete = !path.iter().any(|s| matches!(s, KeySegment::Key(k) if k.is_empty()));
                complete.then(|| (path, starting_value(entry)))
            })
            .collect()
    }
}

/// Fills the first unnamed key of `path` with `name`.
pub fn named(path: Vec<KeySegment>, name: &str) -> Vec<KeySegment> {
    let mut done = false;
    path.into_iter()
        .map(|s| match s {
            KeySegment::Key(k) if k.is_empty() && !done => {
                done = true;
                KeySegment::Key(name.to_owned())
            }
            other => other,
        })
        .collect()
}

/// The template of one member of a collection: `window_rule` → `window_rule[]`.
pub fn member_template(anchor: &str, kind: GroupKind) -> Option<PathTemplate> {
    let text = if kind == GroupKind::Records { format!("{anchor}[]") } else { anchor.to_owned() };
    PathTemplate::parse(&text).ok()
}

/// A value to give a newly created setting; Bézier curves start as the CSS `ease` curve.
pub fn starting_value(entry: &OptionEntry) -> Value {
    if entry.format.as_deref() == Some("bezier") {
        let mut a = toml_edit::Array::new();
        for v in [0.25, 0.1, 0.25, 1.0] {
            a.push(v);
        }
        return Value::Array(a);
    }
    initial_value(entry)
}
