//! The terminal interface's state and key handling. Drawing is in `view.rs`.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::rc::Rc;
use toml_edit::{Table, Value};
use umbriel_config_core::backend::Umbriel;
use umbriel_config_core::schema::{OptionEntry, PathTemplate};
use umbriel_config_core::{commit, format_path, KeySegment};
use umbriel_settings_model::i18n::{self, tr, trf, Language};
use umbriel_settings_model::keybinds::{self, split_action, Binding};
use umbriel_settings_model::meta::{Group, GroupKind, Item, Page};
use umbriel_settings_model::prefs;
use umbriel_settings_model::state::{member_template, named, State};
use umbriel_settings_model::values::{display_name, initial_value, is_hex_color, literal, number_of, text_mode, text_of, value_of};

pub type Items = Rc<Vec<(String, Item)>>;

pub enum Row {
    Header(String),
    Note(String),
    Setting { path: Vec<KeySegment>, entry: OptionEntry, item: Option<Item>, nested: bool, context: Option<String> },
    Member { path: Vec<KeySegment>, title: String, origin: Option<String> },
    AddSetting { member: Vec<KeySegment>, items: Items },
    AddMember { kind: GroupKind, anchor: String, items: Items },
    AddMapEntry { anchor: String, entry: OptionEntry },
    AddKeybind,
    Keybind { chord: String, binding: Binding, origin: Option<String> },
    Empty,
}

impl Row {
    pub fn selectable(&self) -> bool {
        !matches!(self, Row::Header(_) | Row::Note(_) | Row::Empty)
    }

    pub fn path(&self) -> Option<&[KeySegment]> {
        match self {
            Row::Setting { path, .. } | Row::Member { path, .. } => Some(path),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Focus {
    Pages,
    Settings,
}

/// What a line of typed text is for.
pub enum Purpose {
    Value(Vec<KeySegment>),
    InstanceName { anchor: String, items: Items },
    MapName { anchor: String, entry: OptionEntry },
    SettingName { path: Vec<KeySegment>, entry: OptionEntry },
    FormField(usize),
}

pub struct Input {
    pub title: String,
    pub text: String,
    /// Cursor position in characters.
    pub cursor: usize,
    pub error: Option<String>,
    pub purpose: Purpose,
}

pub enum Choice {
    Enum(Vec<KeySegment>),
    AddSetting(Vec<KeySegment>),
    Action,
}

pub struct PickOption {
    pub label: String,
    pub detail: String,
    pub value: String,
}

pub struct Pick {
    pub title: String,
    pub options: Vec<PickOption>,
    pub filter: String,
    pub selected: usize,
    pub choice: Choice,
}

impl Pick {
    pub fn visible(&self) -> Vec<&PickOption> {
        let needle = self.filter.to_lowercase();
        self.options
            .iter()
            .filter(|o| needle.is_empty() || format!("{} {} {}", o.label, o.detail, o.value).to_lowercase().contains(&needle))
            .collect()
    }
}

pub enum After {
    Write,
    Revert,
    Quit,
    Delete(Vec<KeySegment>),
}

pub struct Confirm {
    pub title: String,
    pub body: Vec<String>,
    /// `None` when there is nothing to confirm, only something to read.
    pub after: Option<After>,
}

pub struct Hit {
    pub page: usize,
    pub path: Vec<KeySegment>,
    pub label: String,
    pub place: String,
}

pub struct Search {
    pub query: String,
    pub hits: Vec<Hit>,
    pub selected: usize,
}

/// The shortcut editor; its fields are listed by `FORM_FIELDS`.
pub struct Form {
    pub old: Option<String>,
    pub chord: String,
    pub action: String,
    pub args: String,
    pub binding: Binding,
    pub field: usize,
}

pub const FORM_FIELDS: [&str; 9] = [
    "Shortcut",
    "Action",
    "Arguments",
    "Action on release (optional)",
    "Repeat while held",
    "Allow on the lock screen",
    "Allow while an app inhibits shortcuts",
    "Cooldown",
    "Only in submap (optional)",
];

impl Form {
    pub fn text(&self, field: usize) -> String {
        match field {
            0 => self.chord.clone(),
            1 => self.action.clone(),
            2 => self.args.clone(),
            3 => self.binding.release.clone(),
            7 => self.binding.cooldown_ms.to_string(),
            8 => self.binding.submap.clone(),
            _ => String::new(),
        }
    }

    pub fn flag(&self, field: usize) -> Option<bool> {
        match field {
            4 => Some(self.binding.repeat),
            5 => Some(self.binding.allow_when_locked),
            6 => Some(self.binding.allow_when_inhibited),
            _ => None,
        }
    }
}

pub struct App {
    pub state: State,
    pub page: usize,
    pub focus: Focus,
    pub rows: Vec<Row>,
    pub cursor: usize,
    pub input: Option<Input>,
    pub pick: Option<Pick>,
    pub confirm: Option<Confirm>,
    pub search: Option<Search>,
    pub form: Option<Form>,
    pub help: bool,
    pub message: Option<String>,
    pub quit: bool,
}

fn key(name: &str) -> KeySegment {
    KeySegment::Key(name.to_owned())
}

impl App {
    pub fn new(state: State) -> App {
        let mut app = App {
            state,
            page: 0,
            focus: Focus::Pages,
            rows: Vec::new(),
            cursor: 0,
            input: None,
            pick: None,
            confirm: None,
            search: None,
            form: None,
            help: false,
            message: None,
            quit: false,
        };
        app.rebuild();
        app
    }

    pub fn pages(&self) -> &[Page] {
        &self.state.meta.page
    }

    pub fn dirty(&self) -> bool {
        !self.state.session.changes().is_empty()
    }

    // ---- building the rows of the current page ----

    pub fn rebuild(&mut self) {
        let page = self.pages()[self.page].clone();
        let mut rows = Vec::new();
        let mut done_anchors = Vec::new();
        for group in &page.group {
            match group.kind {
                GroupKind::Fields => self.fields(&mut rows, group),
                GroupKind::Map => self.map(&mut rows, group),
                GroupKind::Keybinds => self.keybinds(&mut rows, group),
                GroupKind::Instances | GroupKind::Records => {
                    let anchor = group.anchor.clone().unwrap_or_default();
                    if done_anchors.contains(&anchor) {
                        continue;
                    }
                    done_anchors.push(anchor.clone());
                    let sections: Vec<&Group> = page.group.iter().filter(|g| g.anchor.as_deref() == Some(&anchor)).collect();
                    self.collection(&mut rows, &page, group, &anchor, &sections);
                }
            }
        }
        self.rows = rows;
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        if !self.rows.get(self.cursor).is_some_and(Row::selectable) {
            self.move_cursor(1);
        }
    }

    fn header(rows: &mut Vec<Row>, title: &str, description: Option<&String>) {
        rows.push(Row::Header(tr(title)));
        if let Some(d) = description {
            rows.push(Row::Note(tr(d)));
        }
    }

    fn fields(&self, rows: &mut Vec<Row>, group: &Group) {
        Self::header(rows, &group.title, group.description.as_ref());
        for item in &group.items {
            let (Some(entry), Ok(template)) = (self.state.schema.get(&item.path), PathTemplate::parse(&item.path)) else { continue };
            let path = template.instantiate(&[]);
            if path.iter().any(|s| matches!(s, KeySegment::Key(k) if k.is_empty())) {
                continue;
            }
            rows.push(Row::Setting { path, entry: entry.clone(), item: Some(item.clone()), nested: false, context: None });
        }
    }

    fn collection(&self, rows: &mut Vec<Row>, page: &Page, group: &Group, anchor: &str, sections: &[&Group]) {
        if sections.len() > 1 {
            Self::header(rows, &page.title, None);
        } else {
            Self::header(rows, &group.title, group.description.as_ref());
        }
        let Some(template) = member_template(anchor, group.kind) else { return };
        let items: Items = Rc::new(sections.iter().flat_map(|g| g.items.iter().map(move |i| (g.title.clone(), i.clone()))).collect());
        let leaves = self.state.leaves();
        let members = self.state.members(group.kind, &template);
        if members.is_empty() {
            rows.push(Row::Empty);
        }
        let leaf_only = items.len() == 1 && PathTemplate::parse(&items[0].1.path).is_ok_and(|t| t.len() == template.len());
        for (index, member) in members.iter().enumerate() {
            let origin = self.state.member_origin(member);
            rows.push(Row::Member { path: member.clone(), title: self.state.member_title(group.kind, member, index), origin: origin.clone() });
            for (_, item) in items.iter() {
                let (Some(entry), Ok(t)) = (self.state.schema.get(&item.path), PathTemplate::parse(&item.path)) else { continue };
                for leaf in leaves.iter().filter(|l| l.starts_with(member) && t.matches(l)) {
                    rows.push(Row::Setting {
                        path: leaf.clone(),
                        entry: entry.clone(),
                        item: Some(item.clone()),
                        nested: true,
                        context: origin.clone(),
                    });
                }
            }
            if !leaf_only {
                rows.push(Row::AddSetting { member: member.clone(), items: items.clone() });
            }
        }
        rows.push(Row::AddMember { kind: group.kind, anchor: anchor.to_owned(), items });
    }

    fn map(&self, rows: &mut Vec<Row>, group: &Group) {
        Self::header(rows, &group.title, group.description.as_ref());
        let (Some(anchor), Some(item)) = (group.anchor.clone(), group.items.first()) else { return };
        let (Some(entry), Ok(template)) = (self.state.schema.get(&item.path), PathTemplate::parse(&item.path)) else { return };
        let leaves: Vec<_> = self.state.leaves().into_iter().filter(|l| template.matches(l)).collect();
        if leaves.is_empty() {
            rows.push(Row::Empty);
        }
        for leaf in leaves {
            rows.push(Row::Setting { path: leaf, entry: entry.clone(), item: None, nested: false, context: None });
        }
        rows.push(Row::AddMapEntry { anchor, entry: entry.clone() });
    }

    fn keybinds(&self, rows: &mut Vec<Row>, group: &Group) {
        Self::header(rows, &group.title, group.description.as_ref());
        rows.push(Row::AddKeybind);
        for (chord, (binding, origin)) in keybinds::bindings(&self.state) {
            rows.push(Row::Keybind { chord, binding, origin });
        }
    }

    // ---- moving around ----

    fn move_cursor(&mut self, step: isize) {
        if self.rows.is_empty() {
            return;
        }
        let mut i = self.cursor as isize;
        loop {
            i += step;
            if i < 0 || i >= self.rows.len() as isize {
                // Nothing selectable that way: stay, or find the nearest selectable row.
                if !self.rows.get(self.cursor).is_some_and(Row::selectable) {
                    if let Some(first) = self.rows.iter().position(Row::selectable) {
                        self.cursor = first;
                    }
                }
                return;
            }
            if self.rows[i as usize].selectable() {
                self.cursor = i as usize;
                return;
            }
        }
    }

    pub fn open_page(&mut self, page: usize) {
        self.page = page.min(self.pages().len() - 1);
        self.cursor = 0;
        self.rebuild();
    }

    /// Selects the row for `path` on the current page; false if there is none.
    pub fn select(&mut self, path: &[KeySegment]) -> bool {
        match self.rows.iter().position(|r| r.path() == Some(path)) {
            Some(i) => {
                self.cursor = i;
                self.focus = Focus::Settings;
                true
            }
            None => false,
        }
    }

    pub fn current_row(&self) -> Option<&Row> {
        self.rows.get(self.cursor).filter(|r| r.selectable())
    }

    // ---- edits ----

    fn report(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                let cursor_path = self.current_row().and_then(Row::path).map(<[KeySegment]>::to_vec);
                self.rebuild();
                if let Some(path) = cursor_path {
                    self.select(&path);
                }
            }
            Err(e) => self.message = Some(e),
        }
    }

    fn set(&mut self, path: &[KeySegment], value: Value) {
        let result = self.state.session.set(path, value);
        self.report(result);
    }

    fn remove(&mut self, path: &[KeySegment]) {
        let result = self.state.session.remove(path);
        self.report(result);
    }

    fn open_input(&mut self, title: String, text: String, purpose: Purpose) {
        let cursor = text.chars().count();
        self.input = Some(Input { title, text, cursor, error: None, purpose });
    }

    /// Enter on a row.
    fn activate(&mut self) {
        let Some(row) = self.current_row() else { return };
        match row {
            Row::Setting { path, entry, item, .. } => {
                let (path, entry, item) = (path.clone(), entry.clone(), item.clone());
                self.edit_setting(path, entry, item);
            }
            Row::AddSetting { member, items } => {
                let missing = self.state.missing_items(member, items);
                let options = missing
                    .iter()
                    .map(|(section, item, path)| PickOption { label: tr(&item.label), detail: tr(section), value: format_path(path) })
                    .collect();
                self.pick = Some(Pick { title: tr("Add a setting"), options, filter: String::new(), selected: 0, choice: Choice::AddSetting(member.clone()) });
            }
            Row::AddMember { kind: GroupKind::Records, anchor, .. } => {
                let anchor = anchor.clone();
                let result = self.state.session.append(&[key(&anchor)], Table::new());
                self.report(result);
                // Show the new entry: the last member of this collection.
                if let Some(i) = self.rows.iter().rposition(|r| matches!(r, Row::Member { path, .. } if path.first() == Some(&key(&anchor)))) {
                    self.cursor = i;
                }
            }
            Row::AddMember { anchor, items, .. } => {
                let purpose = Purpose::InstanceName { anchor: anchor.clone(), items: items.clone() };
                self.open_input(tr("Name"), String::new(), purpose);
            }
            Row::AddMapEntry { anchor, entry } => {
                let purpose = Purpose::MapName { anchor: anchor.clone(), entry: entry.clone() };
                self.open_input(tr("Name"), String::new(), purpose);
            }
            Row::AddKeybind => self.form = Some(Form { old: None, chord: String::new(), action: String::new(), args: String::new(), binding: Binding::default(), field: 0 }),
            Row::Keybind { chord, binding, .. } => {
                let (name, args) = split_action(&binding.action);
                self.form = Some(Form {
                    old: Some(chord.clone()),
                    chord: chord.clone(),
                    action: name.to_owned(),
                    args: args.to_owned(),
                    binding: binding.clone(),
                    field: 0,
                });
            }
            Row::Member { .. } | Row::Header(_) | Row::Note(_) | Row::Empty => {}
        }
    }

    fn edit_setting(&mut self, path: Vec<KeySegment>, entry: OptionEntry, item: Option<Item>) {
        let value = self.state.current(&path).value;
        let title = item.as_ref().map(|i| tr(&i.label)).unwrap_or_else(|| format_path(&path));
        match entry.kind.as_str() {
            "bool" => {
                let on = value.and_then(|v| v.as_bool()).unwrap_or(false);
                self.set(&path, Value::from(!on));
            }
            "enum" => {
                let mut values = entry.values.clone().unwrap_or_default();
                let now = value.as_ref().and_then(|v| v.as_str()).map(str::to_owned);
                if let Some(now) = &now {
                    if !values.contains(now) {
                        values.push(now.clone());
                    }
                }
                let options: Vec<PickOption> = values
                    .iter()
                    .map(|v| PickOption {
                        label: item.as_ref().and_then(|i| i.value_labels.get(v)).map(|l| tr(l)).unwrap_or_else(|| v.clone()),
                        detail: String::new(),
                        value: v.clone(),
                    })
                    .collect();
                let selected = now.and_then(|n| values.iter().position(|v| *v == n)).unwrap_or(0);
                self.pick = Some(Pick { title, options, filter: String::new(), selected, choice: Choice::Enum(path) });
            }
            kind => {
                let text = match (&value, kind) {
                    (Some(v), "int" | "float") => literal(v),
                    (Some(v), _) => text_of(v, text_mode(kind)),
                    (None, _) => String::new(),
                };
                self.open_input(title, text, Purpose::Value(path));
            }
        }
    }

    /// `+`/`-` on a number.
    fn step(&mut self, direction: f64) {
        let Some(Row::Setting { path, entry, .. }) = self.current_row() else { return };
        if !matches!(entry.kind.as_str(), "int" | "float") {
            return;
        }
        let (path, entry) = (path.clone(), entry.clone());
        let now = self.state.current(&path).value;
        let now = now.as_ref().and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64))).unwrap_or(0.0);
        let span = entry.max.unwrap_or(1.0e6) - entry.min.unwrap_or(-1.0e6);
        let step = if entry.kind == "int" { 1.0 } else if span <= 2.0 { 0.01 } else if span <= 20.0 { 0.05 } else { 0.5 };
        let target = ((now + direction * step) * 1000.0).round() / 1000.0;
        let target = target.clamp(entry.min.unwrap_or(f64::MIN), entry.max.unwrap_or(f64::MAX));
        let value = if entry.kind == "int" { Value::from(target as i64) } else { Value::from(target) };
        self.set(&path, value);
    }

    /// `d`/Delete: reset a setting, delete a member or a shortcut.
    fn delete(&mut self) {
        match self.current_row() {
            Some(Row::Setting { path, .. }) => {
                let path = path.clone();
                if self.state.current(&path).is_set {
                    self.remove(&path);
                }
            }
            Some(Row::Member { path, title, .. }) => {
                let path = path.clone();
                self.confirm = Some(Confirm { title: trf("Delete {}?", &[title]), body: Vec::new(), after: Some(After::Delete(path)) });
            }
            Some(Row::Keybind { chord, .. }) => {
                let path = vec![key("keybinds"), key(chord)];
                self.remove(&path);
            }
            _ => {}
        }
    }

    fn submit_input(&mut self) {
        let Some(input) = self.input.as_mut() else { return };
        let text = input.text.clone();
        let result: Result<(), String> = match &input.purpose {
            Purpose::Value(path) => {
                let path = path.clone();
                let entry = self.state.schema.find(&path).cloned();
                match entry.map(|e| parse_for(&e, &text)) {
                    Some(Ok(value)) => self.state.session.set(&path, value),
                    Some(Err(e)) => Err(e),
                    None => Err(tr("Not a value")),
                }
            }
            Purpose::InstanceName { anchor, items } => {
                let name = text.trim();
                if name.is_empty() {
                    return;
                }
                let edits = self.state.new_instance(anchor, name, items);
                edits.into_iter().try_for_each(|(path, value)| self.state.session.set(&path, value))
            }
            Purpose::MapName { anchor, entry } => {
                let name = text.trim().to_owned();
                if name.is_empty() {
                    return;
                }
                let path = vec![key(anchor), key(&name)];
                let entry = entry.clone();
                self.input = None;
                let result = self.state.session.set(&path, initial_value(&entry));
                self.report(result);
                self.select(&path);
                self.open_input(name, String::new(), Purpose::Value(path));
                return;
            }
            Purpose::SettingName { path, entry } => {
                let name = text.trim();
                if name.is_empty() {
                    return;
                }
                let path = named(path.clone(), name);
                self.state.session.set(&path, initial_value(entry))
            }
            Purpose::FormField(field) => {
                let field = *field;
                if let Some(form) = self.form.as_mut() {
                    match field {
                        0 => form.chord = text.trim().to_owned(),
                        1 => form.action = text.trim().to_owned(),
                        2 => form.args = text.trim().to_owned(),
                        3 => form.binding.release = text.trim().to_owned(),
                        7 => match text.trim().parse::<i64>() {
                            Ok(ms) if ms >= 0 => form.binding.cooldown_ms = ms,
                            _ => {
                                if let Some(input) = self.input.as_mut() {
                                    input.error = Some(trf("Not a whole number: {}", &[&text]));
                                }
                                return;
                            }
                        },
                        8 => form.binding.submap = text.trim().to_owned(),
                        _ => {}
                    }
                }
                Ok(())
            }
        };
        match result {
            Ok(()) => {
                let path = match &self.input.as_ref().map(|i| &i.purpose) {
                    Some(Purpose::Value(path)) => Some(path.clone()),
                    _ => None,
                };
                self.input = None;
                self.report(Ok(()));
                if let Some(path) = path {
                    self.select(&path);
                }
            }
            Err(e) => {
                if let Some(input) = self.input.as_mut() {
                    input.error = Some(e);
                }
            }
        }
    }

    fn submit_pick(&mut self) {
        let Some(pick) = self.pick.take() else { return };
        let Some(option) = pick.visible().get(pick.selected).map(|o| o.value.clone()) else { return };
        match pick.choice {
            Choice::Enum(path) => self.set(&path, Value::from(option.as_str())),
            Choice::AddSetting(member) => {
                let Some((_, item, path)) = self.missing_for(&member, &option) else { return };
                let Some(entry) = self.state.schema.get(&item.path).cloned() else { return };
                if path.iter().any(|s| matches!(s, KeySegment::Key(k) if k.is_empty())) {
                    self.open_input(tr("Name"), String::new(), Purpose::SettingName { path, entry });
                } else {
                    self.set(&path, umbriel_settings_model::state::starting_value(&entry));
                    self.select(&path);
                }
            }
            Choice::Action => {
                if let Some(form) = self.form.as_mut() {
                    form.action = option;
                }
            }
        }
    }

    fn missing_for(&self, member: &[KeySegment], path_text: &str) -> Option<(String, Item, Vec<KeySegment>)> {
        let items: Vec<(String, Item)> = self
            .rows
            .iter()
            .find_map(|r| match r {
                Row::AddSetting { member: m, items } if m == member => Some(items.as_ref().clone()),
                _ => None,
            })
            .unwrap_or_default();
        self.state
            .missing_items(member, &items)
            .into_iter()
            .find(|(_, _, p)| format_path(p) == path_text)
            .map(|(s, i, p)| (s.to_owned(), i.clone(), p))
    }

    fn save_form(&mut self) {
        let Some(form) = self.form.as_ref() else { return };
        if form.chord.trim().is_empty() || form.action.trim().is_empty() {
            self.message = Some(tr("Enter the keys of the shortcut"));
            return;
        }
        let mut binding = form.binding.clone();
        binding.action = if form.args.is_empty() { form.action.clone() } else { format!("{} {}", form.action, form.args) };
        let (old, chord) = (form.old.clone(), form.chord.clone());
        let result = keybinds::save(&mut self.state.session, old.as_deref(), &chord, &binding);
        if result.is_ok() {
            self.form = None;
        }
        self.report(result);
        if let Some(i) = self.rows.iter().position(|r| matches!(r, Row::Keybind { chord: c, .. } if *c == chord)) {
            self.cursor = i;
        }
    }

    // ---- saving ----

    pub fn save(&mut self) {
        if !self.dirty() {
            return;
        }
        let staging = match commit::stage(&self.state.session) {
            Ok(s) => s,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        let validation = self.state.backend.as_ref().map(|b| commit::validate(b as &dyn Umbriel, &self.state.session, &staging));
        drop(staging);
        self.confirm = Some(match validation {
            Some(Ok(v)) if !v.blocks_saving() => return self.write(),
            Some(Ok(v)) => {
                let errors = v.new.iter().any(|d| d.is_error());
                let body = v
                    .new
                    .iter()
                    .map(|d| match (&d.file, d.line) {
                        (Some(f), Some(l)) => format!("{}:{l}: {}", display_name(std::path::Path::new(f)), d.message),
                        _ => d.message.clone(),
                    })
                    .collect();
                let title = if errors { tr("umbriel rejects these changes") } else { tr("umbriel warns about these changes") };
                Confirm { title, body, after: (!errors).then_some(After::Write) }
            }
            Some(Err(e)) => Confirm { title: tr("Could not check the configuration"), body: vec![e], after: Some(After::Write) },
            None => Confirm {
                title: tr("Save without checking?"),
                body: vec![tr("umbriel was not found, so the configuration cannot be checked before it is written.")],
                after: Some(After::Write),
            },
        });
    }

    fn write(&mut self) {
        match commit::write(&mut self.state.session) {
            Ok(files) => {
                let names: Vec<String> = files.iter().map(|f| display_name(f)).collect();
                self.message = Some(trf("Saved {}", &[&names.join(", ")]));
            }
            Err(e) => self.message = Some(e),
        }
        self.rebuild();
    }

    fn confirmed(&mut self, after: After) {
        match after {
            After::Write => self.write(),
            After::Revert => {
                let result = self.state.session.revert();
                self.report(result);
            }
            After::Quit => self.quit = true,
            After::Delete(path) => self.remove(&path),
        }
    }

    // ---- search ----

    fn update_search(&mut self) {
        let Some(search) = self.search.as_mut() else { return };
        let needle = search.query.trim().to_lowercase();
        search.hits.clear();
        search.selected = 0;
        if needle.is_empty() {
            return;
        }
        for (index, page) in self.state.meta.page.iter().enumerate() {
            for group in &page.group {
                for item in &group.items {
                    let label = tr(&item.label);
                    let description = item.description.as_deref().map(tr).unwrap_or_default();
                    let haystack = format!("{label} {} {} {description}", item.label, item.path).to_lowercase();
                    if !haystack.contains(&needle) {
                        continue;
                    }
                    let Ok(template) = PathTemplate::parse(&item.path) else { continue };
                    search.hits.push(Hit {
                        page: index,
                        path: template.instantiate(&[]),
                        label,
                        place: format!("{} › {}", tr(&page.title), tr(&group.title)),
                    });
                }
            }
        }
    }

    fn jump(&mut self) {
        let Some(search) = self.search.take() else { return };
        let Some(hit) = search.hits.get(search.selected) else { return };
        let path = hit.path.clone();
        self.open_page(hit.page);
        self.focus = Focus::Settings;
        // Settings inside collections have no single row; land on the page.
        self.select(&path);
    }

    fn set_language(&mut self, language: Language) {
        i18n::set_language(language);
        let code = match language {
            Language::English => "en",
            Language::SimplifiedChinese => "zh_CN",
        };
        prefs::save(&prefs::Prefs { language: Some(code.to_owned()) });
        self.rebuild();
    }

    // ---- keys ----

    pub fn handle(&mut self, event: KeyEvent) {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        self.message = None;
        if self.help {
            self.help = false;
            return;
        }
        if let Some(confirm) = self.confirm.take() {
            match (event.code, confirm.after) {
                (KeyCode::Char('y') | KeyCode::Enter, Some(after)) => self.confirmed(after),
                (KeyCode::Char('n') | KeyCode::Esc, _) | (_, None) => {}
                (_, Some(after)) => self.confirm = Some(Confirm { after: Some(after), ..confirm }),
            }
            return;
        }
        if self.input.is_some() {
            return self.input_key(event);
        }
        if self.pick.is_some() {
            return self.pick_key(event);
        }
        if self.search.is_some() {
            return self.search_key(event);
        }
        if self.form.is_some() {
            return self.form_key(event);
        }
        match event.code {
            KeyCode::Char('s') if ctrl => self.save(),
            KeyCode::Char('c') if ctrl => self.ask_quit(),
            KeyCode::Char('q') => self.ask_quit(),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('/') => {
                self.search = Some(Search { query: String::new(), hits: Vec::new(), selected: 0 });
            }
            KeyCode::Char('w') => self.save(),
            KeyCode::Char('u') if self.dirty() => {
                self.confirm = Some(Confirm { title: tr("Discard unsaved changes"), body: Vec::new(), after: Some(After::Revert) });
            }
            KeyCode::Char('L') => {
                let next = if i18n::language() == Language::English { Language::SimplifiedChinese } else { Language::English };
                self.set_language(next);
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = if self.focus == Focus::Pages { Focus::Settings } else { Focus::Pages };
            }
            _ if self.focus == Focus::Pages => self.pages_key(event),
            _ => self.settings_key(event),
        }
    }

    fn ask_quit(&mut self) {
        if self.dirty() {
            self.confirm = Some(Confirm { title: tr("Quit without saving?"), body: Vec::new(), after: Some(After::Quit) });
        } else {
            self.quit = true;
        }
    }

    fn pages_key(&mut self, event: KeyEvent) {
        let last = self.pages().len() - 1;
        match event.code {
            KeyCode::Up | KeyCode::Char('k') => self.open_page(self.page.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => self.open_page((self.page + 1).min(last)),
            KeyCode::Home | KeyCode::Char('g') => self.open_page(0),
            KeyCode::End | KeyCode::Char('G') => self.open_page(last),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.focus = Focus::Settings,
            KeyCode::Esc => self.ask_quit(),
            _ => {}
        }
    }

    fn settings_key(&mut self, event: KeyEvent) {
        match event.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::PageUp => (0..10).for_each(|_| self.move_cursor(-1)),
            KeyCode::PageDown => (0..10).for_each(|_| self.move_cursor(1)),
            KeyCode::Home | KeyCode::Char('g') => {
                self.cursor = 0;
                if !self.rows.first().is_some_and(Row::selectable) {
                    self.move_cursor(1);
                }
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.cursor = self.rows.len().saturating_sub(1);
                if !self.rows.last().is_some_and(Row::selectable) {
                    self.move_cursor(-1);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.activate(),
            KeyCode::Char('+') | KeyCode::Char('=') => self.step(1.0),
            KeyCode::Char('-') => self.step(-1.0),
            KeyCode::Char('d') | KeyCode::Delete => self.delete(),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Esc => self.focus = Focus::Pages,
            _ => {}
        }
    }

    fn input_key(&mut self, event: KeyEvent) {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        let Some(input) = self.input.as_mut() else { return };
        let at = |text: &str, chars: usize| text.char_indices().nth(chars).map_or(text.len(), |(i, _)| i);
        match event.code {
            KeyCode::Esc => self.input = None,
            KeyCode::Enter => self.submit_input(),
            KeyCode::Char('u') if ctrl => {
                input.text.clear();
                input.cursor = 0;
            }
            KeyCode::Char(c) if !ctrl => {
                let i = at(&input.text, input.cursor);
                input.text.insert(i, c);
                input.cursor += 1;
                input.error = None;
            }
            KeyCode::Backspace if input.cursor > 0 => {
                input.cursor -= 1;
                let i = at(&input.text, input.cursor);
                input.text.remove(i);
            }
            KeyCode::Delete if input.cursor < input.text.chars().count() => {
                let i = at(&input.text, input.cursor);
                input.text.remove(i);
            }
            KeyCode::Left => input.cursor = input.cursor.saturating_sub(1),
            KeyCode::Right => input.cursor = (input.cursor + 1).min(input.text.chars().count()),
            KeyCode::Home => input.cursor = 0,
            KeyCode::End => input.cursor = input.text.chars().count(),
            _ => {}
        }
    }

    fn pick_key(&mut self, event: KeyEvent) {
        let Some(pick) = self.pick.as_mut() else { return };
        let count = pick.visible().len();
        match event.code {
            KeyCode::Esc => self.pick = None,
            KeyCode::Enter => self.submit_pick(),
            KeyCode::Up => pick.selected = pick.selected.saturating_sub(1),
            KeyCode::Down => pick.selected = (pick.selected + 1).min(count.saturating_sub(1)),
            KeyCode::PageUp => pick.selected = pick.selected.saturating_sub(10),
            KeyCode::PageDown => pick.selected = (pick.selected + 10).min(count.saturating_sub(1)),
            KeyCode::Backspace => {
                pick.filter.pop();
                pick.selected = 0;
            }
            KeyCode::Char(c) => {
                pick.filter.push(c);
                pick.selected = 0;
            }
            _ => {}
        }
    }

    fn search_key(&mut self, event: KeyEvent) {
        let Some(search) = self.search.as_mut() else { return };
        match event.code {
            KeyCode::Esc => self.search = None,
            KeyCode::Enter => self.jump(),
            KeyCode::Up => search.selected = search.selected.saturating_sub(1),
            KeyCode::Down => search.selected = (search.selected + 1).min(search.hits.len().saturating_sub(1)),
            KeyCode::Backspace => {
                search.query.pop();
                self.update_search();
            }
            KeyCode::Char(c) => {
                search.query.push(c);
                self.update_search();
            }
            _ => {}
        }
    }

    fn form_key(&mut self, event: KeyEvent) {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        let Some(form) = self.form.as_mut() else { return };
        match event.code {
            KeyCode::Esc => self.form = None,
            KeyCode::Char('s') if ctrl => self.save_form(),
            KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => form.field = form.field.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => form.field = (form.field + 1).min(FORM_FIELDS.len() - 1),
            KeyCode::Enter | KeyCode::Char(' ') => {
                let field = form.field;
                match field {
                    4 => form.binding.repeat = !form.binding.repeat,
                    5 => form.binding.allow_when_locked = !form.binding.allow_when_locked,
                    6 => form.binding.allow_when_inhibited = !form.binding.allow_when_inhibited,
                    1 => {
                        let options = self
                            .state
                            .actions
                            .iter()
                            .map(|a| PickOption { label: a.name.clone(), detail: tr(&a.summary), value: a.name.clone() })
                            .collect();
                        let title = tr(FORM_FIELDS[1]);
                        self.pick = Some(Pick { title, options, filter: String::new(), selected: 0, choice: Choice::Action });
                    }
                    _ => {
                        let text = form.text(field);
                        self.open_input(tr(FORM_FIELDS[field]), text, Purpose::FormField(field));
                    }
                }
            }
            _ => {}
        }
    }
}

/// Parses typed text as a value for `entry`.
fn parse_for(entry: &OptionEntry, text: &str) -> Result<Value, String> {
    match entry.kind.as_str() {
        "int" | "float" => number_of(text, entry),
        "color" if !is_hex_color(text.trim()) => Err(tr("Use #rrggbb or #rrggbbaa")),
        "color" => Ok(Value::from(text.trim())),
        kind => value_of(text, text_mode(kind)),
    }
}
