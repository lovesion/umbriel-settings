//! `data/ui-meta.toml`: where each config key appears in the UI and what it is called.
//! Strings here are English msgids; `i18n::tr` translates them.

use serde::Deserialize;
use std::collections::BTreeMap;

const UI_META: &str = include_str!("../../../data/ui-meta.toml");

#[derive(Clone, Debug, Deserialize)]
pub struct Meta {
    pub page: Vec<Page>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub icon: String,
    #[serde(default)]
    pub group: Vec<Group>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    Fields,
    Instances,
    Records,
    Map,
    Keybinds,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Group {
    pub title: String,
    pub description: Option<String>,
    pub kind: GroupKind,
    pub anchor: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Restart {
    /// The compositor must be restarted.
    Restart,
    /// Applied when the session starts (autostart, environment).
    NextStart,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Item {
    pub path: String,
    pub label: String,
    pub description: Option<String>,
    #[serde(default)]
    pub value_labels: BTreeMap<String, String>,
    pub restart: Option<Restart>,
    pub unit: Option<String>,
}

impl Meta {
    pub fn load() -> Result<Self, String> {
        toml::from_str(UI_META).map_err(|e| format!("ui-meta.toml: {e}"))
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use umbriel_config_core::schema::Schema;

    /// Every setting in the bundled option list has a place in the interface.
    #[test]
    fn covers_schema() {
        let meta = Meta::load().unwrap();
        let schema: Schema = serde_json::from_str(include_str!("../../../data/schema-snapshot.json")).unwrap();
        let listed: BTreeSet<&str> = meta.page.iter().flat_map(|p| &p.group).flat_map(|g| &g.items).map(|i| i.path.as_str()).collect();
        let known: BTreeSet<&str> = schema.options.iter().map(|o| o.path.as_str()).collect();
        let unknown: Vec<_> = listed.difference(&known).collect();
        assert!(unknown.is_empty(), "not in the schema: {unknown:?}");
        let missing: Vec<_> = schema
            .options
            .iter()
            .filter(|o| !matches!(o.kind.as_str(), "table" | "map" | "array_of_tables"))
            .map(|o| o.path.as_str())
            .filter(|p| !listed.contains(p))
            .collect();
        assert!(missing.is_empty(), "no page lists: {missing:?}");
    }
}
