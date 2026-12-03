//! Keyboard shortcuts. A binding is `"chord" = "action args"` or
//! `"chord" = { action, release, repeat, … }` (fields_keybinds.cpp:28-156); the chord may carry
//! a `submap[name],` prefix.

use crate::catalog::Action;
use crate::i18n::tr;
use crate::state::State;
use crate::values::display_name;
use std::collections::BTreeMap;
use toml_edit::{InlineTable, Value};
use umbriel_config_core::session::Session;
use umbriel_config_core::KeySegment;

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub action: String,
    pub release: String,
    pub repeat: bool,
    pub allow_when_locked: bool,
    pub allow_when_inhibited: bool,
    pub cooldown_ms: i64,
    pub submap: String,
}

impl Default for Binding {
    fn default() -> Self {
        Binding {
            action: String::new(),
            release: String::new(),
            repeat: true,
            allow_when_locked: false,
            allow_when_inhibited: false,
            cooldown_ms: 0,
            submap: String::new(),
        }
    }
}

impl Binding {
    pub fn from_value(value: &Value) -> Self {
        let mut b = Binding::default();
        match value {
            Value::String(s) => b.action = s.value().clone(),
            Value::InlineTable(t) => {
                let text = |k: &str| t.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
                let flag = |k: &str, d: bool| t.get(k).and_then(Value::as_bool).unwrap_or(d);
                b.action = text("action");
                b.release = text("release");
                b.submap = text("submap");
                b.repeat = flag("repeat", true);
                b.allow_when_locked = flag("allow_when_locked", false);
                b.allow_when_inhibited = flag("allow_when_inhibited", false);
                b.cooldown_ms = t.get("cooldown_ms").and_then(Value::as_integer).unwrap_or(0);
            }
            _ => {}
        }
        b
    }

    /// The short string form when nothing but the action is set, else an inline table.
    pub fn to_value(&self) -> Value {
        let simple = Binding { action: self.action.clone(), ..Binding::default() };
        if *self == simple {
            return Value::from(self.action.as_str());
        }
        let mut t = InlineTable::new();
        if !self.action.is_empty() {
            t.insert("action", Value::from(self.action.as_str()));
        }
        if !self.release.is_empty() {
            t.insert("release", Value::from(self.release.as_str()));
        }
        if !self.repeat {
            t.insert("repeat", Value::from(false));
        }
        if self.allow_when_locked {
            t.insert("allow_when_locked", Value::from(true));
        }
        if self.allow_when_inhibited {
            t.insert("allow_when_inhibited", Value::from(true));
        }
        if self.cooldown_ms != 0 {
            t.insert("cooldown_ms", Value::from(self.cooldown_ms));
        }
        if !self.submap.is_empty() {
            t.insert("submap", Value::from(self.submap.as_str()));
        }
        Value::InlineTable(t)
    }
}

/// Every binding in the merged config, keyed by chord, with the file it comes from when that
/// is not the root.
pub fn bindings(state: &State) -> BTreeMap<String, (Binding, Option<String>)> {
    let closure = state.session.closure();
    let root = state.session.root();
    let mut out: BTreeMap<String, (Binding, Option<String>)> = BTreeMap::new();
    let mut tables: BTreeMap<String, InlineTable> = BTreeMap::new();
    for (key, path) in &closure.segments {
        let [KeySegment::Key(top), KeySegment::Key(chord), rest @ ..] = path.as_slice() else { continue };
        if top != "keybinds" {
            continue;
        }
        let origin = closure.leaves.get(key).filter(|o| o.file != root).map(|o| display_name(&o.file));
        let Some(value) = closure.values.get(key) else { continue };
        match rest {
            [] => {
                out.insert(chord.clone(), (Binding::from_value(value), origin));
            }
            [KeySegment::Key(field)] => {
                tables.entry(chord.clone()).or_default().insert(field, value.clone());
                out.entry(chord.clone()).or_insert((Binding::default(), origin));
            }
            _ => {}
        }
    }
    for (chord, table) in tables {
        if let Some(entry) = out.get_mut(&chord) {
            entry.0 = Binding::from_value(&Value::InlineTable(table));
        }
    }
    out
}

/// Replaces the binding at `old` (if any) with `binding` at `chord`.
pub fn save(session: &mut Session, old: Option<&str>, chord: &str, binding: &Binding) -> Result<(), String> {
    let path = |c: &str| [KeySegment::Key("keybinds".into()), KeySegment::Key(c.to_owned())];
    if let Some(old) = old {
        session.remove(&path(old))?;
    }
    // A binding already at the new chord is replaced, not merged.
    if old != Some(chord) {
        let _ = session.remove(&path(chord));
    }
    session.set(&path(chord), binding.to_value())
}

pub fn split_action(action: &str) -> (&str, &str) {
    let action = action.trim();
    match action.split_once(char::is_whitespace) {
        Some((name, args)) => (name, args.trim()),
        None => (action, ""),
    }
}

/// The translated summary of the action a binding runs.
pub fn describe(actions: &[Action], action: &str) -> String {
    let (name, _) = split_action(action);
    actions.iter().find(|a| a.name == name).map(|a| tr(&a.summary)).unwrap_or_default()
}

pub fn pretty_chord(chord: &str) -> String {
    let (submap, keys) = match chord.strip_prefix("submap[").and_then(|r| r.split_once(']')) {
        Some((name, rest)) => (Some(name), rest.trim_start_matches(',')),
        None => (None, chord),
    };
    let keys = keys.split('+').collect::<Vec<_>>().join(" + ");
    match submap {
        Some(name) => format!("[{name}] {keys}"),
        None => keys,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_round_trips_between_string_and_table_forms() {
        let simple = Binding { action: "spawn kitty".into(), ..Binding::default() };
        assert_eq!(simple.to_value().as_str(), Some("spawn kitty"));
        assert_eq!(Binding::from_value(&simple.to_value()), simple);
        let full = Binding { repeat: false, release: "overview-close".into(), ..simple };
        let value = full.to_value();
        assert!(value.is_inline_table());
        assert_eq!(Binding::from_value(&value), full);
    }

    #[test]
    fn chords_are_shown_with_their_submap() {
        assert_eq!(pretty_chord("submap[resize],Mod+H"), "[resize] Mod + H");
        assert_eq!(pretty_chord("Mod+Shift+Q"), "Mod + Shift + Q");
    }
}
