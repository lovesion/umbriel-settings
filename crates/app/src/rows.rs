//! One preferences row per config key, chosen from the key's schema type.

use crate::app::{current, Ctx};
use umbriel_settings_model::values::{is_hex_color, text_mode, text_of, value_of, TextMode};
use crate::i18n::{tr, trf};
use crate::meta::{Item, Restart};
use adw::prelude::*;
use gtk::gdk;
use std::rc::Rc;
use toml_edit::Value;
use umbriel_config_core::schema::OptionEntry;
use umbriel_config_core::KeySegment;

pub struct RowSpec<'a> {
    pub path: Vec<KeySegment>,
    pub entry: &'a OptionEntry,
    pub item: Option<&'a Item>,
    /// Resetting removes the row itself (settings listed only while set).
    pub reset_removes_row: bool,
    /// The file the enclosing entry is defined in; values from it need no "Set in" note.
    pub context_file: Option<String>,
}

pub fn title(spec: &RowSpec) -> String {
    match spec.item {
        Some(item) => tr(&item.label),
        None => match spec.path.last() {
            Some(KeySegment::Key(k)) => k.clone(),
            _ => spec.entry.path.clone(),
        },
    }
}

/// Description and when the setting takes effect; does not change while the page is shown.
fn static_subtitle(spec: &RowSpec) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(d) = spec.item.and_then(|i| i.description.as_deref()) {
        lines.push(tr(d));
    }
    match spec.item.and_then(|i| i.restart) {
        Some(Restart::Restart) => lines.push(tr("Takes effect after umbriel is restarted.")),
        Some(Restart::NextStart) => lines.push(tr("Takes effect the next time umbriel starts.")),
        None => {}
    }
    lines
}

pub fn build(ctx: &Ctx, spec: RowSpec) -> gtk::Widget {
    let kind = spec.entry.kind.as_str();
    let row: adw::ActionRow = match kind {
        _ if crate::optional::wanted(&spec) => crate::optional::row(ctx, &spec),
        "bool" => bool_row(ctx, &spec).upcast(),
        "int" | "float" => number_row(ctx, &spec).upcast(),
        "enum" => enum_row(ctx, &spec).upcast(),
        "color" => color_row(ctx, &spec),
        _ => match crate::lists::element(spec.entry) {
            Some(element) => crate::lists::row(ctx, &spec.path, spec.entry, spec.item, element, &title(&spec)),
            None => text_row(ctx, &spec),
        },
    };
    row.set_title(&title(&spec));
    row.set_use_markup(false);
    row.set_tooltip_text(Some(&umbriel_config_core::format_path(&spec.path)));
    add_reset(ctx, &row, &spec);
    let refresh_subtitle = {
        let (ctx2, row, path, fixed, context) = (ctx.clone(), row.clone(), spec.path.clone(), static_subtitle(&spec), spec.context_file.clone());
        move || {
            let mut lines = fixed.clone();
            if let Some(file) = current(&ctx2, &path).from_include.filter(|f| Some(f) != context.as_ref()) {
                lines.push(trf("Set in {}", &[&file]));
            }
            row.set_subtitle(&lines.join("\n"));
        }
    };
    refresh_subtitle();
    ctx.register_refresh(refresh_subtitle);
    row.upcast()
}

fn add_reset(ctx: &Ctx, row: &adw::ActionRow, spec: &RowSpec) {
    let button = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(tr("Reset to default"))
        .css_classes(["flat"])
        .build();
    let (path, removes_row) = (spec.path.clone(), spec.reset_removes_row);
    let ctx2 = ctx.clone();
    button.connect_clicked(move |_| {
        if removes_row {
            ctx2.remove(&path);
        } else {
            let p = path.clone();
            ctx2.edit(false, move |s| s.remove(&p));
        }
    });
    row.add_suffix(&button);
    let (ctx2, path, button2) = (ctx.clone(), spec.path.clone(), button.clone());
    let update = move || button2.set_visible(current(&ctx2, &path).is_set);
    update();
    ctx.register_refresh(update);
}

fn bool_row(ctx: &Ctx, spec: &RowSpec) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    let refresh = {
        let row = row.clone();
        move || row.set_active(current(&ctx2, &path).value.and_then(|v| v.as_bool()).unwrap_or(false))
    };
    with_guard(ctx, &refresh);
    ctx.register_refresh(refresh);
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    row.connect_active_notify(move |row| {
        if !ctx2.updating.get() {
            ctx2.set(&path, Value::from(row.is_active()));
        }
    });
    row
}

/// Range, step and decimal places of the spin button for a number setting.
pub fn spin_range(entry: &OptionEntry) -> (f64, f64, f64, u32) {
    let integral = entry.kind == "int";
    let min = entry.min.unwrap_or(if integral { i32::MIN as f64 } else { -1.0e6 });
    let max = entry.max.unwrap_or(if integral { i32::MAX as f64 } else { 1.0e6 });
    let step = if integral {
        1.0
    } else if max - min <= 2.0 {
        0.01
    } else if max - min <= 20.0 {
        0.05
    } else {
        0.5
    };
    let digits = if integral { 0 } else if step < 0.05 { 3 } else { 2 };
    (min, max, step, digits)
}

fn number_row(ctx: &Ctx, spec: &RowSpec) -> adw::SpinRow {
    let integral = spec.entry.kind == "int";
    let (min, max, step, digits) = spin_range(spec.entry);
    let row = adw::SpinRow::with_range(min, max, step);
    row.set_digits(digits);
    if let Some(unit) = spec.item.and_then(|i| i.unit.as_deref()) {
        row.add_suffix(&gtk::Label::builder().label(unit).css_classes(["dim-label"]).build());
    }
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    let refresh = {
        let row = row.clone();
        move || {
            let value = current(&ctx2, &path).value;
            let number = value.as_ref().and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
            row.set_value(number.unwrap_or(0.0));
        }
    };
    with_guard(ctx, &refresh);
    ctx.register_refresh(refresh);
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    row.connect_value_notify(move |row| {
        if ctx2.updating.get() {
            return;
        }
        let value = if integral { Value::from(row.value().round() as i64) } else { Value::from(round(row.value(), row.digits())) };
        ctx2.set(&path, value);
    });
    row
}

pub fn round(value: f64, digits: u32) -> f64 {
    let scale = 10f64.powi(digits as i32);
    (value * scale).round() / scale
}

fn enum_row(ctx: &Ctx, spec: &RowSpec) -> adw::ComboRow {
    let mut values: Vec<String> = spec.entry.values.clone().unwrap_or_default();
    // An alias or a value from a newer umbriel still has to be shown.
    if let Some(v) = current(ctx, &spec.path).value.as_ref().and_then(|v| v.as_str()) {
        if !values.iter().any(|x| x == v) {
            values.push(v.to_owned());
        }
    }
    let labels: Vec<String> = values
        .iter()
        .map(|v| spec.item.and_then(|i| i.value_labels.get(v)).map(|l| tr(l)).unwrap_or_else(|| v.clone()))
        .collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder().model(&gtk::StringList::new(&label_refs)).build();
    let values = Rc::new(values);
    let (ctx2, path, values2) = (ctx.clone(), spec.path.clone(), values.clone());
    let refresh = {
        let row = row.clone();
        move || {
            let value = current(&ctx2, &path).value;
            let index = value.as_ref().and_then(|v| v.as_str()).and_then(|v| values2.iter().position(|x| x == v));
            row.set_selected(index.map(|i| i as u32).unwrap_or(gtk::INVALID_LIST_POSITION));
        }
    };
    with_guard(ctx, &refresh);
    ctx.register_refresh(refresh);
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    row.connect_selected_notify(move |row| {
        if ctx2.updating.get() {
            return;
        }
        if let Some(value) = values.get(row.selected() as usize) {
            ctx2.set(&path, Value::from(value.as_str()));
        }
    });
    row
}

fn color_row(ctx: &Ctx, spec: &RowSpec) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::builder().with_alpha(true).build()));
    button.set_valign(gtk::Align::Center);
    let entry = gtk::Entry::builder().width_chars(10).max_width_chars(10).valign(gtk::Align::Center).build();
    row.add_suffix(&entry);
    row.add_suffix(&button);
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    let refresh = {
        let (button, entry) = (button.clone(), entry.clone());
        move || {
            let text = current(&ctx2, &path).value.and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
            if !entry.has_focus() {
                entry.set_text(&text);
            }
            if let Ok(rgba) = gdk::RGBA::parse(text.as_str()) {
                button.set_rgba(&rgba);
            }
        }
    };
    with_guard(ctx, &refresh);
    ctx.register_refresh(refresh);
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    button.connect_rgba_notify(move |button| {
        if !ctx2.updating.get() {
            ctx2.set(&path, Value::from(hex(&button.rgba())));
        }
    });
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    entry.connect_changed(move |entry| {
        if ctx2.updating.get() {
            return;
        }
        let text = entry.text();
        let valid = is_hex_color(&text);
        set_error(entry, !valid);
        if valid {
            ctx2.set(&path, Value::from(text.as_str()));
        }
    });
    row
}

fn hex(rgba: &gdk::RGBA) -> String {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}", c(rgba.red()), c(rgba.green()), c(rgba.blue()), c(rgba.alpha()))
}

fn text_row(ctx: &Ctx, spec: &RowSpec) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    let mode = text_mode(&spec.entry.kind);
    let entry = gtk::Entry::builder().valign(gtk::Align::Center).hexpand(true).width_chars(18).build();
    if mode == TextMode::Literal {
        entry.add_css_class("monospace");
    }
    let placeholder = if spec.entry.default.is_none() { tr("Not set") } else if mode == TextMode::Literal { tr("TOML value") } else { String::new() };
    entry.set_placeholder_text(Some(&placeholder));
    if let Some(values) = spec.entry.values.as_ref().filter(|v| !v.is_empty()) {
        row.add_suffix(&suggestions(&entry, values, spec.item));
    }
    row.add_suffix(&entry);
    if spec.entry.format.as_deref() == Some("path") && spec.entry.kind == "string" {
        row.add_suffix(&file_button(&entry));
    }
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    let refresh = {
        let entry = entry.clone();
        move || {
            if entry.has_focus() {
                return;
            }
            let text = current(&ctx2, &path).value.map(|v| text_of(&v, mode)).unwrap_or_default();
            if entry.text() != text {
                entry.set_text(&text);
            }
            set_error(&entry, false);
        }
    };
    with_guard(ctx, &refresh);
    ctx.register_refresh(refresh);
    let (ctx2, path) = (ctx.clone(), spec.path.clone());
    entry.connect_changed(move |entry| {
        if ctx2.updating.get() {
            return;
        }
        match value_of(&entry.text(), mode) {
            Ok(value) => {
                set_error(entry, false);
                ctx2.set(&path, value);
            }
            Err(e) => {
                set_error(entry, true);
                entry.set_tooltip_text(Some(&e));
            }
        }
    });
    row
}

fn suggestions(entry: &gtk::Entry, values: &[String], item: Option<&Item>) -> gtk::MenuButton {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let popover = gtk::Popover::builder().child(&list).build();
    for value in values {
        let label = item.and_then(|i| i.value_labels.get(value)).map(|l| tr(l)).unwrap_or_else(|| value.clone());
        let button = gtk::Button::builder().label(&label).css_classes(["flat"]).build();
        let (entry, value, popover2) = (entry.clone(), value.clone(), popover.clone());
        button.connect_clicked(move |_| {
            entry.set_text(&value);
            popover2.popdown();
        });
        list.append(&button);
    }
    gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(tr("Suggested values"))
        .css_classes(["flat"])
        .popover(&popover)
        .build()
}

fn file_button(entry: &gtk::Entry) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name("document-open-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(tr("Choose a file"))
        .css_classes(["flat"])
        .build();
    let entry = entry.clone();
    button.connect_clicked(move |button| {
        let dialog = gtk::FileDialog::builder().title(tr("Choose a file")).modal(true).build();
        let window = button.root().and_downcast::<gtk::Window>();
        let entry = entry.clone();
        dialog.open(window.as_ref(), gtk::gio::Cancellable::NONE, move |result| {
            if let Some(path) = result.ok().and_then(|f| f.path()) {
                entry.set_text(&path.to_string_lossy());
            }
        });
    });
    button
}

fn set_error(widget: &impl IsA<gtk::Widget>, error: bool) {
    if error {
        widget.add_css_class("error");
    } else {
        widget.remove_css_class("error");
        widget.set_tooltip_text(None);
    }
}

/// Runs a refresher once while change signals are suppressed.
pub fn with_guard(ctx: &Ctx, refresh: &impl Fn()) {
    let was = ctx.updating.replace(true);
    refresh();
    ctx.updating.set(was);
}
