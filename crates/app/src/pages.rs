//! Builds one settings page from its `ui-meta.toml` description.

use crate::app::Ctx;
use umbriel_settings_model::state::{member_template, named};
use umbriel_settings_model::values::initial_value;
use crate::i18n::{tr, trf};
use crate::keybinds;
use crate::meta::{Group, GroupKind, Item, Page};
use crate::rows::{self, RowSpec};
use adw::prelude::*;
use std::collections::BTreeSet;
use std::rc::Rc;
use toml_edit::{Table, Value};
use umbriel_config_core::schema::{OptionEntry, PathTemplate};
use umbriel_config_core::KeySegment;

pub fn build(ctx: &Ctx, page: &Page) -> adw::PreferencesPage {
    let preferences = adw::PreferencesPage::new();
    let mut rendered_anchors = BTreeSet::new();
    for group in &page.group {
        let widget = adw::PreferencesGroup::builder().title(tr(&group.title)).build();
        if let Some(d) = &group.description {
            widget.set_description(Some(&tr(d)));
        }
        match group.kind {
            GroupKind::Fields => fields(ctx, &widget, group),
            GroupKind::Keybinds => keybinds::build(ctx, &widget, group),
            GroupKind::Map => map(ctx, &widget, group),
            GroupKind::Instances | GroupKind::Records => {
                let anchor = group.anchor.clone().unwrap_or_default();
                if !rendered_anchors.insert(anchor.clone()) {
                    continue;
                }
                // Several groups may describe the same collection; their items form sections of one list.
                let sections: Vec<&Group> = page.group.iter().filter(|g| g.anchor.as_deref() == Some(&anchor)).collect();
                if sections.len() > 1 {
                    widget.set_title(&tr(&page.title));
                    widget.set_description(None);
                }
                collection(ctx, &widget, group.kind, &anchor, &sections);
            }
        }
        preferences.add(&widget);
    }
    preferences
}

fn entry_for(ctx: &Ctx, template: &str) -> Option<OptionEntry> {
    ctx.state.borrow().schema.get(template).cloned()
}

fn fields(ctx: &Ctx, widget: &adw::PreferencesGroup, group: &Group) {
    for item in &group.items {
        let Some(entry) = entry_for(ctx, &item.path) else { continue };
        let Ok(template) = PathTemplate::parse(&item.path) else { continue };
        let path = template.instantiate(&[]);
        widget.add(&rows::build(ctx, RowSpec { path, entry: &entry, item: Some(item), reset_removes_row: false, context_file: None }));
    }
}

fn leaves(ctx: &Ctx) -> Vec<Vec<KeySegment>> {
    ctx.state.borrow().leaves()
}

fn collection(ctx: &Ctx, widget: &adw::PreferencesGroup, kind: GroupKind, anchor: &str, sections: &[&Group]) {
    let Some(anchor_t) = member_template(anchor, kind) else { return };
    let items: Vec<(String, Item)> = sections.iter().flat_map(|g| g.items.iter().map(move |i| (g.title.clone(), i.clone()))).collect();
    let items = Rc::new(items);
    let all_leaves = leaves(ctx);

    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(if kind == GroupKind::Records { tr("Add rule") } else { tr("Add") })
        .css_classes(["flat"])
        .build();
    widget.set_header_suffix(Some(&add));
    {
        let (ctx, anchor, items) = (ctx.clone(), anchor.to_owned(), items.clone());
        add.connect_clicked(move |button| {
            if kind == GroupKind::Records {
                ctx.append(&[KeySegment::Key(anchor.clone())], Table::new());
            } else {
                add_instance(&ctx, button, &anchor, &items);
            }
        });
    }

    let members = ctx.state.borrow().members(kind, &anchor_t);
    if members.is_empty() {
        widget.add(&adw::ActionRow::builder().title(tr("Nothing configured yet")).css_classes(["dim-label"]).build());
    }
    for (index, member) in members.iter().enumerate() {
        let expander = adw::ExpanderRow::builder().title(ctx.state.borrow().member_title(kind, member, index)).build();
        expander.set_use_markup(false);
        let origin = ctx.state.borrow().member_origin(member);
        if let Some(file) = &origin {
            expander.set_subtitle(&trf("Defined in {}", &[file]));
        }
        // A leaf instance (`animation.beziers.<name>`) is edited directly.
        for (_, item) in items.iter() {
            let Some(entry) = entry_for(ctx, &item.path) else { continue };
            let Ok(template) = PathTemplate::parse(&item.path) else { continue };
            for leaf in all_leaves.iter().filter(|l| l.starts_with(member) && template.matches(l)) {
                let spec = RowSpec { path: leaf.clone(), entry: &entry, item: Some(item), reset_removes_row: true, context_file: origin.clone() };
                expander.add_row(&rows::build(ctx, spec));
            }
        }
        if !(items.len() == 1 && items[0].1.path == anchor_t_path(anchor, kind)) {
            expander.add_row(&add_setting_row(ctx, member.clone(), items.clone()));
        }
        let delete = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text(tr("Delete"))
            .css_classes(["flat"])
            .build();
        let (ctx2, member2) = (ctx.clone(), member.clone());
        delete.connect_clicked(move |_| ctx2.remove(&member2));
        expander.add_suffix(&delete);
        widget.add(&expander);
    }
}

fn anchor_t_path(anchor: &str, kind: GroupKind) -> String {
    if kind == GroupKind::Records { format!("{anchor}[]") } else { anchor.to_owned() }
}

/// A row with a menu of the settings not yet present in `member`.
fn add_setting_row(ctx: &Ctx, member: Vec<KeySegment>, items: Rc<Vec<(String, Item)>>) -> gtk::Widget {
    let row = adw::ActionRow::builder().title(tr("Add a setting")).activatable(false).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let search = gtk::SearchEntry::builder().placeholder_text(tr("Search settings")).build();
    let scroller = gtk::ScrolledWindow::builder().child(&list).min_content_height(320).max_content_height(420).propagate_natural_height(true).min_content_width(360).build();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    content.append(&search);
    content.append(&scroller);
    let popover = gtk::Popover::builder().child(&content).build();
    let missing = ctx.state.borrow().missing_items(&member, &items);
    let mut entries = Vec::new();
    for (section, item, path) in missing {
        let open_ended = path.iter().skip(member.len()).any(|s| matches!(s, KeySegment::Key(k) if k.is_empty()));
        let label = tr(&item.label);
        let button_row = adw::ActionRow::builder().title(&label).subtitle(tr(section)).activatable(true).build();
        button_row.set_use_markup(false);
        let (ctx2, item2, path2, popover2) = (ctx.clone(), item.clone(), path.clone(), popover.clone());
        button_row.connect_activated(move |r| {
            popover2.popdown();
            let Some(entry) = entry_for(&ctx2, &item2.path) else { return };
            if open_ended {
                ask_name(r.upcast_ref(), &tr("Name"), {
                    let (ctx3, path3, entry) = (ctx2.clone(), path2.clone(), entry.clone());
                    move |name| {
                        ctx3.set_structural(&named(path3.clone(), &name), initial_value(&entry));
                    }
                });
            } else {
                ctx2.set_structural(&path2, initial_value(&entry));
            }
        });
        list.append(&button_row);
        entries.push((button_row, format!("{} {} {}", label.to_lowercase(), item.label.to_lowercase(), item.path)));
    }
    let entries = Rc::new(entries);
    search.connect_search_changed(move |search| {
        let needle = search.text().to_lowercase();
        for (row, haystack) in entries.iter() {
            row.set_visible(needle.is_empty() || haystack.contains(&needle));
        }
    });
    let button = gtk::MenuButton::builder()
        .icon_name("list-add-symbolic")
        .valign(gtk::Align::Center)
        .tooltip_text(tr("Add a setting"))
        .css_classes(["flat"])
        .popover(&popover)
        .build();
    row.add_suffix(&button);
    row.upcast()
}

fn add_instance(ctx: &Ctx, button: &gtk::Button, anchor: &str, items: &Rc<Vec<(String, Item)>>) {
    let (ctx2, anchor, items) = (ctx.clone(), anchor.to_owned(), items.clone());
    ask_name(button.upcast_ref(), &tr("Name"), move |name| {
        let edits = ctx2.state.borrow().new_instance(&anchor, &name, &items);
        ctx2.edit(true, move |session| edits.into_iter().try_for_each(|(path, value)| session.set(&path, value)));
    });
}

/// Asks for a name in a dialog and calls `then` with a non-empty answer.
pub fn ask_name(parent: &gtk::Widget, heading: &str, then: impl Fn(String) + 'static) {
    let entry = gtk::Entry::builder().activates_default(true).build();
    let dialog = adw::AlertDialog::builder().heading(heading).extra_child(&entry).default_response("ok").close_response("cancel").build();
    dialog.add_responses(&[("cancel", &tr("Cancel")), ("ok", &tr("Add"))]);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.connect_response(None, move |_, response| {
        let name = entry.text().trim().to_owned();
        if response == "ok" && !name.is_empty() {
            then(name);
        }
    });
    dialog.present(Some(parent));
}

fn map(ctx: &Ctx, widget: &adw::PreferencesGroup, group: &Group) {
    let Some(anchor) = group.anchor.clone() else { return };
    let Some(item) = group.items.first().cloned() else { return };
    let Some(entry) = entry_for(ctx, &item.path) else { return };
    let Ok(template) = PathTemplate::parse(&item.path) else { return };
    let mut any = false;
    for leaf in leaves(ctx).iter().filter(|l| template.matches(l)) {
        any = true;
        widget.add(&rows::build(ctx, RowSpec { path: leaf.clone(), entry: &entry, item: None, reset_removes_row: true, context_file: None }));
    }
    if !any {
        widget.add(&adw::ActionRow::builder().title(tr("Nothing configured yet")).css_classes(["dim-label"]).build());
    }
    let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text(tr("Add")).css_classes(["flat"]).build();
    let ctx2 = ctx.clone();
    add.connect_clicked(move |button| {
        let (ctx3, anchor) = (ctx2.clone(), anchor.clone());
        ask_name(button.upcast_ref(), &tr("Name"), move |name| {
            ctx3.set_structural(&[KeySegment::Key(anchor.clone()), KeySegment::Key(name)], Value::from(""));
        });
    });
    widget.set_header_suffix(Some(&add));
}
