//! Rows for list-valued settings: a summary in the row, the list edited in a dialog.

use crate::app::{current, literal, Ctx};
use crate::i18n::{tr, trf};
use crate::meta::Item;
use adw::prelude::*;
use gtk::pango;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use toml_edit::Value;
use umbriel_config_core::schema::OptionEntry;
use umbriel_config_core::KeySegment;

#[derive(Clone, Copy, PartialEq)]
pub enum Element {
    Text,
    Number,
}

/// The list kinds edited element by element. Bézier points and the tablet calibration
/// matrix have a fixed length and stay a TOML literal.
pub fn element(entry: &OptionEntry) -> Option<Element> {
    match entry.kind.as_str() {
        "string_array" | "string_or_string_array" | "enum_or_array" => Some(Element::Text),
        "float_array" if entry.format.is_none() && !entry.path.ends_with("calibration_matrix") => Some(Element::Number),
        _ => None,
    }
}

/// The elements of a list value; a lone string counts as a list of one.
fn elements(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(s) => Some(vec![s.value().clone()]),
        Value::Array(array) => array
            .iter()
            .map(|v| match v {
                Value::String(s) => Some(s.value().clone()),
                Value::Float(f) => Some(f.value().to_string()),
                Value::Integer(i) => Some(i.value().to_string()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn label_of(item: Option<&Item>, value: &str) -> String {
    item.and_then(|i| i.value_labels.get(value)).map(|l| tr(l)).unwrap_or_else(|| value.to_owned())
}

struct Spec {
    path: Vec<KeySegment>,
    kind: String,
    values: Vec<String>,
    item: Option<Item>,
    element: Element,
    title: String,
}

impl Spec {
    /// Types that also take a single value store a one-element list as that value.
    fn single_allowed(&self) -> bool {
        matches!(self.kind.as_str(), "string_or_string_array" | "enum_or_array")
    }

    fn value(&self, items: &[String]) -> Result<Option<Value>, String> {
        let items: Vec<&str> = items.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if self.single_allowed() {
            match items.as_slice() {
                [] => return Ok(None),
                [one] => return Ok(Some(Value::from(*one))),
                _ => {}
            }
        }
        let mut array = toml_edit::Array::new();
        for item in items {
            match self.element {
                Element::Text => array.push(item),
                Element::Number => array.push(item.parse::<f64>().map_err(|_| trf("Not a number: {}", &[item]))?),
            }
        }
        Ok(Some(Value::Array(array)))
    }
}

pub fn row(ctx: &Ctx, path: &[KeySegment], entry: &OptionEntry, item: Option<&Item>, element: Element, title: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder().activatable(true).build();
    let summary = gtk::Label::builder()
        .ellipsize(pango::EllipsizeMode::End)
        .max_width_chars(30)
        .css_classes(["dim-label"])
        .build();
    row.add_suffix(&summary);
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let spec = Rc::new(Spec {
        path: path.to_vec(),
        kind: entry.kind.clone(),
        values: entry.values.clone().unwrap_or_default(),
        item: item.cloned(),
        element,
        title: title.to_owned(),
    });
    let refresh = {
        let (ctx, spec) = (ctx.clone(), spec.clone());
        move || {
            let text = match current(&ctx, &spec.path).value {
                None => tr("Not set"),
                Some(value) => match elements(&value) {
                    Some(items) if items.is_empty() => tr("Empty"),
                    Some(items) => items.iter().map(|v| label_of(spec.item.as_ref(), v)).collect::<Vec<_>>().join(", "),
                    None => literal(&value),
                },
            };
            summary.set_label(&text);
        }
    };
    refresh();
    ctx.register_refresh(refresh);
    let ctx = ctx.clone();
    row.connect_activated(move |row| open(&ctx, row, spec.clone()));
    row
}

fn open(ctx: &Ctx, row: &adw::ActionRow, spec: Rc<Spec>) {
    let Some(items) = current(ctx, &spec.path).value.map_or(Some(Vec::new()), |v| elements(&v)) else {
        ctx.toast(&tr("This value can only be edited in the configuration file."));
        return;
    };
    let dialog = adw::Dialog::builder().title(&spec.title).content_width(480).content_height(520).build();
    let cancel = gtk::Button::with_label(&tr("Cancel"));
    let apply = gtk::Button::builder().label(tr("Apply")).css_classes(["suggested-action"]).build();
    let header = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&apply);
    let group = adw::PreferencesGroup::new();
    let page = adw::PreferencesPage::new();
    page.add(&group);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));

    // Enumerations without a meaningful order are a set of switches.
    let read: Box<dyn Fn() -> Vec<String>> = if spec.kind == "enum_or_array" && !spec.values.is_empty() {
        let switches: Vec<(String, adw::SwitchRow)> = spec
            .values
            .iter()
            .map(|v| {
                let switch = adw::SwitchRow::builder().title(label_of(spec.item.as_ref(), v)).active(items.contains(v)).build();
                group.add(&switch);
                (v.clone(), switch)
            })
            .collect();
        Box::new(move || switches.iter().filter(|(_, s)| s.is_active()).map(|(v, _)| v.clone()).collect())
    } else {
        let editor = Editor::new(&group, &spec, items);
        Box::new(move || editor.model.borrow().clone())
    };

    let d = dialog.clone();
    cancel.connect_clicked(move |_| {
        d.close();
    });
    let (ctx, d) = (ctx.clone(), dialog.clone());
    apply.connect_clicked(move |_| match spec.value(&read()) {
        Ok(Some(value)) => {
            ctx.set(&spec.path, value);
            d.close();
        }
        Ok(None) => {
            if current(&ctx, &spec.path).is_set {
                let path = spec.path.clone();
                ctx.edit(false, move |s| s.remove(&path));
            }
            d.close();
        }
        Err(e) => ctx.toast(&e),
    });
    dialog.present(Some(row));
}

/// An ordered list of free-text elements.
struct Editor {
    list: gtk::ListBox,
    model: RefCell<Vec<String>>,
    spec: Rc<Spec>,
    this: Weak<Editor>,
}

impl Editor {
    fn new(group: &adw::PreferencesGroup, spec: &Rc<Spec>, items: Vec<String>) -> Rc<Editor> {
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        group.add(&list);
        let editor = Rc::new_cyclic(|this| Editor { list, model: RefCell::new(items), spec: spec.clone(), this: this.clone() });
        let add = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(tr("Add"))
            .css_classes(["flat"])
            .build();
        let this = editor.this.clone();
        add.connect_clicked(move |_| {
            if let Some(editor) = this.upgrade() {
                editor.push(String::new());
            }
        });
        let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        if !spec.values.is_empty() {
            suffix.append(&editor.suggestions());
        }
        suffix.append(&add);
        group.set_header_suffix(Some(&suffix));
        editor.fill(None);
        editor
    }

    fn push(&self, value: String) {
        let index = {
            let mut model = self.model.borrow_mut();
            model.push(value);
            model.len() - 1
        };
        self.fill(Some(index));
    }

    fn suggestions(&self) -> gtk::MenuButton {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let popover = gtk::Popover::builder().child(&column).build();
        for value in &self.spec.values {
            let button = gtk::Button::builder().label(label_of(self.spec.item.as_ref(), value)).css_classes(["flat"]).build();
            let (this, value, popover2) = (self.this.clone(), value.clone(), popover.clone());
            button.connect_clicked(move |_| {
                popover2.popdown();
                if let Some(editor) = this.upgrade() {
                    editor.push(value.clone());
                }
            });
            column.append(&button);
        }
        gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(tr("Suggested values"))
            .css_classes(["flat"])
            .popover(&popover)
            .build()
    }

    /// Rebuilds the rows from the model, focusing row `focus` if given.
    fn fill(&self, focus: Option<usize>) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let items = self.model.borrow().clone();
        if items.is_empty() {
            self.list.append(&adw::ActionRow::builder().title(tr("Empty")).css_classes(["dim-label"]).build());
        }
        for (index, text) in items.iter().enumerate() {
            let row = adw::EntryRow::builder().title(trf("Entry {}", &[&(index + 1).to_string()])).text(text).build();
            if self.spec.element == Element::Number {
                row.set_input_purpose(gtk::InputPurpose::Number);
            }
            let this = self.this.clone();
            let number = self.spec.element == Element::Number;
            row.connect_changed(move |row| {
                let text = row.text().to_string();
                if number && !text.trim().is_empty() && text.trim().parse::<f64>().is_err() {
                    row.add_css_class("error");
                } else {
                    row.remove_css_class("error");
                }
                if let Some(editor) = this.upgrade() {
                    if let Some(slot) = editor.model.borrow_mut().get_mut(index) {
                        *slot = text;
                    }
                }
            });
            let last = items.len() - 1;
            for (icon, tooltip, target, enabled) in [
                ("go-up-symbolic", tr("Move up"), index.wrapping_sub(1), index > 0),
                ("go-down-symbolic", tr("Move down"), index + 1, index < last),
            ] {
                let button = gtk::Button::builder()
                    .icon_name(icon)
                    .tooltip_text(tooltip)
                    .valign(gtk::Align::Center)
                    .sensitive(enabled)
                    .css_classes(["flat"])
                    .build();
                let this = self.this.clone();
                button.connect_clicked(move |_| {
                    if let Some(editor) = this.upgrade() {
                        editor.model.borrow_mut().swap(index, target);
                        editor.fill(Some(target));
                    }
                });
                row.add_suffix(&button);
            }
            let delete = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text(tr("Delete"))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let this = self.this.clone();
            delete.connect_clicked(move |_| {
                if let Some(editor) = this.upgrade() {
                    editor.model.borrow_mut().remove(index);
                    editor.fill(None);
                }
            });
            row.add_suffix(&delete);
            self.list.append(&row);
            if focus == Some(index) {
                row.grab_focus();
            }
        }
    }
}
