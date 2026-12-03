//! The option list (live from umbriel or the bundled snapshot) and the shortcut actions.

use serde::Deserialize;
use umbriel_config_core::backend::{Cli, Umbriel};
use umbriel_config_core::schema::{OptionEntry, PathTemplate, Schema};
use umbriel_config_core::KeySegment;

const SNAPSHOT: &str = include_str!("../../../data/schema-snapshot.json");
const ACTIONS: &str = include_str!("../../../data/actions.json");

pub struct SchemaIndex {
    pub version: String,
    /// False when the bundled snapshot stands in for `umbriel config schema`.
    pub live: bool,
    entries: Vec<(OptionEntry, PathTemplate)>,
}

impl SchemaIndex {
    /// The running umbriel's schema, or the bundled snapshot when umbriel is unavailable.
    pub fn load(backend: Option<&Cli>) -> (Self, Option<String>) {
        let live = backend.map(|b| b.schema_json().and_then(|json| Schema::parse(&json)));
        let (schema, live, problem) = match live {
            Some(Ok(schema)) => (schema, true, None),
            Some(Err(e)) => (Schema::parse(SNAPSHOT).expect("bundled snapshot"), false, Some(e)),
            None => (Schema::parse(SNAPSHOT).expect("bundled snapshot"), false, None),
        };
        let entries = schema
            .options
            .into_iter()
            .filter_map(|entry| PathTemplate::parse(&entry.path).ok().map(|t| (entry, t)))
            .collect();
        (SchemaIndex { version: schema.version, live, entries }, problem)
    }

    pub fn get(&self, template: &str) -> Option<&OptionEntry> {
        self.entries.iter().find(|(e, _)| e.path == template).map(|(e, _)| e)
    }

    /// The schema entry describing a concrete path.
    pub fn find(&self, concrete: &[KeySegment]) -> Option<&OptionEntry> {
        self.entries.iter().find(|(_, t)| t.matches(concrete)).map(|(e, _)| e)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Action {
    pub name: String,
    pub param: String,
    pub summary: String,
}

pub fn load_actions() -> Vec<Action> {
    serde_json::from_str(ACTIONS).expect("bundled actions.json")
}
