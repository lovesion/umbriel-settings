//! Settings without a default of their own: umbriel then uses the device's own value or a
//! parent setting (`animation.windows_in.duration_ms` follows `animation.duration_ms`). While
//! such a setting is unset its row says so instead of showing a made-up value; "Set" starts it.

use crate::app::{current, Ctx};
use crate::i18n::tr;
use crate::rows::{round, spin_range, with_guard, RowSpec};
use adw::prelude::*;
use toml_edit::Value;
use umbriel_settings_model::values::initial_value;

pub fn wanted(spec: &RowSpec) -> bool {
    spec.entry.default.is_none() && matches!(spec.entry.kind.as_str(), "bool" | "int" | "float" | "enum")
}

pub fn row(ctx: &Ctx, spec: &RowSpec) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    let path = spec.path.clone();
    let set_box = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
    let show: Box<dyn Fn(&Value)> = match spec.entry.kind.as_str() {
        "bool" => {
            let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
            set_box.append(&switch);
            let (ctx2, p) = (ctx.clone(), path.clone());
            switch.connect_active_notify(move |s| {
                if !ctx2.updating.get() {
                    ctx2.set(&p, Value::from(s.is_active()));
                }
            });
            Box::new(move |v: &Value| switch.set_active(v.as_bool().unwrap_or(false)))
        }
        "int" | "float" => {
            let integral = spec.entry.kind == "int";
            let (min, max, step, digits) = spin_range(spec.entry);
            let spin = gtk::SpinButton::with_range(min, max, step);
            spin.set_digits(digits);
            spin.set_valign(gtk::Align::Center);
            set_box.append(&spin);
            if let Some(unit) = spec.item.and_then(|i| i.unit.as_deref()) {
                set_box.append(&gtk::Label::builder().label(unit).css_classes(["dim-label"]).build());
            }
            let (ctx2, p) = (ctx.clone(), path.clone());
            spin.connect_value_changed(move |s| {
                if !ctx2.updating.get() {
                    let value = if integral { Value::from(s.value().round() as i64) } else { Value::from(round(s.value(), s.digits())) };
                    ctx2.set(&p, value);
                }
            });
            Box::new(move |v: &Value| spin.set_value(v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).unwrap_or(0.0)))
        }
        _ => {
            let mut values = spec.entry.values.clone().unwrap_or_default();
            // An alias or a value from a newer umbriel still has to be shown.
            if let Some(v) = current(ctx, &path).value.as_ref().and_then(|v| v.as_str()) {
                if !values.iter().any(|x| x == v) {
                    values.push(v.to_owned());
                }
            }
            let labels: Vec<String> =
                values.iter().map(|v| spec.item.and_then(|i| i.value_labels.get(v)).map(|l| tr(l)).unwrap_or_else(|| v.clone())).collect();
            let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            let drop_down = gtk::DropDown::from_strings(&label_refs);
            drop_down.set_valign(gtk::Align::Center);
            set_box.append(&drop_down);
            let values = std::rc::Rc::new(values);
            let (ctx2, p, values2) = (ctx.clone(), path.clone(), values.clone());
            drop_down.connect_selected_notify(move |d| {
                if !ctx2.updating.get() {
                    if let Some(value) = values2.get(d.selected() as usize) {
                        ctx2.set(&p, Value::from(value.as_str()));
                    }
                }
            });
            Box::new(move |v: &Value| {
                let index = v.as_str().and_then(|v| values.iter().position(|x| x == v));
                drop_down.set_selected(index.map(|i| i as u32).unwrap_or(gtk::INVALID_LIST_POSITION));
            })
        }
    };

    let set = gtk::Button::builder().label(tr("Set")).valign(gtk::Align::Center).build();
    let unset_box = gtk::Box::builder().spacing(12).valign(gtk::Align::Center).build();
    unset_box.append(&gtk::Label::builder().label(tr("Not set")).css_classes(["dim-label"]).build());
    unset_box.append(&set);
    let stack = gtk::Stack::builder().hhomogeneous(false).interpolate_size(true).build();
    stack.add_named(&unset_box, Some("unset"));
    stack.add_named(&set_box, Some("set"));
    row.add_suffix(&stack);

    let (ctx2, p, entry) = (ctx.clone(), path.clone(), spec.entry.clone());
    set.connect_clicked(move |_| ctx2.set(&p, initial_value(&entry)));
    let refresh = {
        let ctx2 = ctx.clone();
        move || match current(&ctx2, &path).value {
            Some(value) => {
                show(&value);
                stack.set_visible_child_name("set");
            }
            None => stack.set_visible_child_name("unset"),
        }
    };
    with_guard(ctx, &refresh);
    ctx.register_refresh(refresh);
    row
}
