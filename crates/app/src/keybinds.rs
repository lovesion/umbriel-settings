//! The keyboard shortcut list and its editor.

use crate::app::Ctx;
use umbriel_settings_model::keybinds::{self as model_keybinds, describe, pretty_chord, split_action, Binding};
use crate::i18n::{tr, trf};
use crate::meta::Group;
use adw::prelude::*;
use gtk::{gdk, glib};
use std::collections::BTreeMap;
use std::rc::Rc;

use umbriel_config_core::KeySegment;

/// Every binding in the merged config, keyed by chord.
fn bindings(ctx: &Ctx) -> BTreeMap<String, (Binding, Option<String>)> {
    model_keybinds::bindings(&ctx.state.borrow())
}

pub fn build(ctx: &Ctx, widget: &adw::PreferencesGroup, _group: &Group) {
    let search = gtk::SearchEntry::builder().placeholder_text(tr("Search shortcuts")).hexpand(true).build();
    let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text(tr("Add shortcut")).css_classes(["flat"]).build();
    let header = gtk::Box::builder().spacing(6).build();
    header.append(&search);
    header.append(&add);
    widget.set_header_suffix(Some(&header));
    {
        let ctx = ctx.clone();
        add.connect_clicked(move |button| open_editor(&ctx, button.upcast_ref(), None));
    }
    let actions = ctx.state.borrow().actions.clone();
    let mut rows = Vec::new();
    for (chord, (binding, origin)) in bindings(ctx) {
        let row = adw::ActionRow::builder().title(pretty_chord(&chord)).activatable(true).build();
        row.set_use_markup(false);
        let summary = describe(&actions, &binding.action);
        let mut subtitle = if summary.is_empty() { binding.action.clone() } else { format!("{} · {}", summary, binding.action) };
        if !binding.release.is_empty() {
            subtitle.push_str(&format!("\n{} {}", tr("On release:"), binding.release));
        }
        if let Some(file) = &origin {
            subtitle.push_str(&format!("\n{}", trf("Set in {}", &[file])));
        }
        row.set_subtitle(&subtitle);
        let delete = gtk::Button::builder().icon_name("user-trash-symbolic").valign(gtk::Align::Center).tooltip_text(tr("Delete")).css_classes(["flat"]).build();
        let path = vec![KeySegment::from("keybinds"), KeySegment::Key(chord.clone())];
        let ctx2 = ctx.clone();
        delete.connect_clicked(move |_| ctx2.remove(&path));
        row.add_suffix(&delete);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (ctx2, chord2, binding2) = (ctx.clone(), chord.clone(), binding.clone());
        row.connect_activated(move |row| open_editor(&ctx2, row.upcast_ref(), Some((chord2.clone(), binding2.clone()))));
        widget.add(&row);
        let haystack = format!("{} {} {}", chord, binding.action, summary).to_lowercase();
        rows.push((row, haystack));
    }
    let rows = Rc::new(rows);
    search.connect_search_changed(move |search| {
        let needle = search.text().to_lowercase();
        for (row, haystack) in rows.iter() {
            row.set_visible(needle.is_empty() || haystack.contains(&needle));
        }
    });
}

/// Turns a key press into umbriel's chord syntax (keybind_parse.cpp:51-115).
fn chord_from_event(key: gdk::Key, state: gdk::ModifierType) -> Option<String> {
    let name = key.to_lower().name()?.to_string();
    if ["Shift_L", "Shift_R", "Control_L", "Control_R", "Alt_L", "Alt_R", "Super_L", "Super_R", "Meta_L", "Meta_R", "ISO_Level3_Shift"].contains(&name.as_str()) {
        return None;
    }
    let mut parts = Vec::new();
    for (mask, label) in [
        (gdk::ModifierType::SUPER_MASK, "Super"),
        (gdk::ModifierType::CONTROL_MASK, "Ctrl"),
        (gdk::ModifierType::ALT_MASK, "Alt"),
        (gdk::ModifierType::SHIFT_MASK, "Shift"),
    ] {
        if state.contains(mask) {
            parts.push(label.to_owned());
        }
    }
    parts.push(name);
    Some(parts.join("+"))
}

fn open_editor(ctx: &Ctx, parent: &gtk::Widget, existing: Option<(String, Binding)>) {
    let actions = Rc::new(ctx.state.borrow().actions.clone());
    let (old_chord, binding) = match &existing {
        Some((chord, binding)) => (Some(chord.clone()), binding.clone()),
        None => (None, Binding::default()),
    };
    let (submap, keys) = match old_chord.as_deref().and_then(|c| c.strip_prefix("submap[")).and_then(|r| r.split_once(']')) {
        Some((name, rest)) => (name.to_owned(), rest.trim_start_matches(',').to_owned()),
        None => (String::new(), old_chord.clone().unwrap_or_default()),
    };

    let page = adw::PreferencesPage::new();
    let keys_group = adw::PreferencesGroup::builder().title(tr("Shortcut")).build();
    let chord_row = adw::EntryRow::builder().title(tr("Keys, e.g. Mod+Shift+Q or Mod+WheelUp")).text(&keys).build();
    let record = gtk::ToggleButton::builder().label(tr("Record")).valign(gtk::Align::Center).build();
    chord_row.add_suffix(&record);
    let submap_row = adw::EntryRow::builder().title(tr("Only in submap (optional)")).text(&submap).build();
    keys_group.add(&chord_row);
    keys_group.add(&submap_row);

    let action_group = adw::PreferencesGroup::builder().title(tr("Action")).build();
    let labels: Vec<String> = actions.iter().map(|a| format!("{} — {}", tr(&a.summary), a.name)).collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let action_row = adw::ComboRow::builder().title(tr("Action")).model(&gtk::StringList::new(&label_refs)).enable_search(true).build();
    action_row.set_expression(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), None::<&gtk::Expression>, "string")));
    let (name, args) = split_action(&binding.action);
    if let Some(i) = actions.iter().position(|a| a.name == name) {
        action_row.set_selected(i as u32);
    }
    let args_row = adw::EntryRow::builder().title(tr("Arguments")).text(args).build();
    let update_hint = {
        let (actions, args_row, action_row) = (actions.clone(), args_row.clone(), action_row.clone());
        move || {
            let param = actions.get(action_row.selected() as usize).map(|a| a.param.clone()).unwrap_or_default();
            args_row.set_visible(!param.is_empty());
            args_row.set_title(&if param.is_empty() { tr("Arguments") } else { trf("Arguments: {}", &[&param]) });
        }
    };
    update_hint();
    action_row.connect_selected_notify(move |_| update_hint());
    action_group.add(&action_row);
    action_group.add(&args_row);

    let options = adw::PreferencesGroup::builder().title(tr("Options")).build();
    let release_row = adw::EntryRow::builder().title(tr("Action on release (optional)")).text(&binding.release).build();
    let repeat_row = adw::SwitchRow::builder().title(tr("Repeat while held")).active(binding.repeat).build();
    let locked_row = adw::SwitchRow::builder().title(tr("Allow on the lock screen")).active(binding.allow_when_locked).build();
    let inhibited_row = adw::SwitchRow::builder()
        .title(tr("Allow while an app inhibits shortcuts"))
        .active(binding.allow_when_inhibited)
        .build();
    let cooldown_row = adw::SpinRow::with_range(0.0, 3_600_000.0, 50.0);
    cooldown_row.set_title(&tr("Cooldown"));
    cooldown_row.set_subtitle(&tr("Minimum time between two triggers, in milliseconds"));
    cooldown_row.set_value(binding.cooldown_ms as f64);
    for row in [release_row.upcast_ref::<gtk::Widget>(), repeat_row.upcast_ref(), locked_row.upcast_ref(), inhibited_row.upcast_ref(), cooldown_row.upcast_ref()] {
        options.add(row);
    }
    page.add(&keys_group);
    page.add(&action_group);
    page.add(&options);

    let save = gtk::Button::builder().label(tr("Save")).css_classes(["suggested-action"]).build();
    let cancel = gtk::Button::builder().label(tr("Cancel")).build();
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&page));
    let title = if existing.is_some() { tr("Edit Shortcut") } else { tr("Add Shortcut") };
    let dialog = adw::Dialog::builder().title(title).content_width(560).content_height(680).child(&toolbar).build();

    // While recording, the next non-modifier key press becomes the chord.
    let keys_controller = gtk::EventControllerKey::new();
    keys_controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (record, chord_row) = (record.clone(), chord_row.clone());
        keys_controller.connect_key_pressed(move |_, key, _, state| {
            if !record.is_active() {
                return glib::Propagation::Proceed;
            }
            if let Some(chord) = chord_from_event(key, state) {
                chord_row.set_text(&chord);
                record.set_active(false);
            }
            glib::Propagation::Stop
        });
    }
    dialog.add_controller(keys_controller);

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| {
            dialog.close();
        });
    }
    let ctx2 = ctx.clone();
    let dialog2 = dialog.clone();
    save.connect_clicked(move |_| {
        let keys = chord_row.text().trim().to_owned();
        if keys.is_empty() {
            ctx2.toast(&tr("Enter the keys of the shortcut"));
            return;
        }
        let submap = submap_row.text().trim().to_owned();
        let chord = if submap.is_empty() { keys } else { format!("submap[{submap}],{keys}") };
        let name = actions.get(action_row.selected() as usize).map(|a| a.name.clone()).unwrap_or_default();
        let args = args_row.text().trim().to_owned();
        let action = if args.is_empty() || !args_row.is_visible() { name } else { format!("{name} {args}") };
        let binding = Binding {
            action,
            release: release_row.text().trim().to_owned(),
            repeat: repeat_row.is_active(),
            allow_when_locked: locked_row.is_active(),
            allow_when_inhibited: inhibited_row.is_active(),
            cooldown_ms: cooldown_row.value() as i64,
            submap: binding.submap.clone(),
        };
        let path = vec![KeySegment::from("keybinds"), KeySegment::Key(chord)];
        let old = old_chord.clone().map(|c| vec![KeySegment::from("keybinds"), KeySegment::Key(c)]);
        ctx2.edit(true, move |session| {
            // A binding may switch between the string and table forms, so drop the old one first.
            // One from a read-only file cannot be removed; the root then overrides it.
            if let Some(old) = &old {
                let _ = session.remove(old);
            }
            let _ = session.remove(&path);
            session.set(&path, binding.to_value())
        });
        dialog2.close();
    });
    dialog.present(Some(parent));
}
