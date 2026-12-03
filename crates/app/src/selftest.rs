//! `--self-test`: operates the widgets the way a user would (switch, drop-down, spin button,
//! text and color entries, list dialog, add rule, delete shortcut, reset, save) and checks what
//! reaches the configuration. It saves, so run it on a scratch copy of a configuration.

use crate::app::{current, Ctx};
use crate::i18n::tr;
use adw::prelude::*;
use gtk::glib;
use std::time::Duration;
use toml_edit::Value;
use umbriel_config_core::KeySegment;

fn key_path(dotted: &str) -> Vec<KeySegment> {
    dotted.split('.').map(|k| KeySegment::Key(k.to_owned())).collect()
}

/// Mapped widgets under `root`, depth first.
fn descendants(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut out = Vec::new();
    let mut child = root.first_child();
    while let Some(w) = child {
        if w.is_mapped() {
            out.push(w.clone());
            out.extend(descendants(&w));
        }
        child = w.next_sibling();
    }
    out
}

fn find<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, test: impl Fn(&T) -> bool) -> Option<T> {
    descendants(root.upcast_ref()).into_iter().filter_map(|w| w.downcast::<T>().ok()).find(|w| test(w))
}

fn row_for(root: &impl IsA<gtk::Widget>, path: &str) -> Option<gtk::Widget> {
    find::<gtk::Widget>(root, |w| w.tooltip_text().as_deref() == Some(path))
}

fn button(root: &impl IsA<gtk::Widget>, tooltip_or_label: &str) -> Option<gtk::Button> {
    find::<gtk::Button>(root, |b| {
        b.is_sensitive() && (b.tooltip_text().as_deref() == Some(tooltip_or_label) || b.label().as_deref() == Some(tooltip_or_label))
    })
}

async fn settle() {
    glib::timeout_future(Duration::from_millis(400)).await;
}

struct Test {
    ctx: Ctx,
    window: adw::ApplicationWindow,
    sidebar: gtk::ListBox,
    failures: usize,
}

impl Test {
    fn check(&mut self, name: &str, result: Result<(), String>) {
        match result {
            Ok(()) => println!("ok    {name}"),
            Err(e) => {
                self.failures += 1;
                println!("FAIL  {name}: {e}");
            }
        }
    }

    async fn open(&self, page: &str) {
        let index = self.ctx.state.borrow().meta.page.iter().position(|p| p.id == page).expect("page id");
        self.sidebar.select_row(self.sidebar.row_at_index(index as i32).as_ref());
        settle().await;
    }

    fn value(&self, path: &str) -> Option<String> {
        current(&self.ctx, &key_path(path)).value.map(|v| v.to_string().trim().to_owned())
    }

    fn expect(&self, path: &str, wanted: &str) -> Result<(), String> {
        match self.value(path) {
            Some(v) if v == wanted => Ok(()),
            other => Err(format!("{path} is {other:?}, expected {wanted}")),
        }
    }

    /// Names of the configured shortcuts.
    fn shortcuts(&self) -> Vec<String> {
        let state = self.ctx.state.borrow();
        let mut names: Vec<String> = state
            .session
            .closure()
            .segments
            .values()
            .filter_map(|s| match s.as_slice() {
                [KeySegment::Key(k), KeySegment::Key(name), ..] if k == "keybinds" => Some(name.clone()),
                _ => None,
            })
            .collect();
        names.dedup();
        names
    }

    fn rules(&self) -> usize {
        let state = self.ctx.state.borrow();
        state.session.closure().entries.keys().filter(|k| k.starts_with("window_rule[") && !k.contains('.')).count()
    }
}

pub fn run(ctx: Ctx, window: adw::ApplicationWindow, sidebar: gtk::ListBox) {
    glib::MainContext::default().spawn_local(async move {
        let mut t = Test { ctx, window, sidebar, failures: 0 };
        settle().await;
        let w = t.window.clone();

        t.open("general").await;
        let before = t.value("general.show_cheatsheet") == Some("true".into());
        let r = match row_for(&w, "general.show_cheatsheet").and_downcast::<adw::SwitchRow>() {
            Some(row) => {
                row.set_active(!before);
                settle().await;
                t.expect("general.show_cheatsheet", &(!before).to_string())
            }
            None => Err("no switch row".into()),
        };
        t.check("switch row writes a boolean", r);

        let r = async {
            let values = t.ctx.state.borrow().schema.get("general.mod_key").and_then(|e| e.values.clone()).unwrap_or_default();
            let alt = values.iter().position(|v| v == "Alt").ok_or("no Alt value")? as u32;
            let row = row_for(&w, "general.mod_key").ok_or("no row")?;
            if let Some(combo) = row.downcast_ref::<adw::ComboRow>() {
                combo.set_selected(alt);
            } else {
                // Without a default the row starts as "Not set" with a button that shows the choice.
                if let Some(set) = button(&row, &tr("Set")) {
                    set.emit_clicked();
                    settle().await;
                }
                find::<gtk::DropDown>(&row, |_| true).ok_or("no drop-down")?.set_selected(alt);
            }
            settle().await;
            t.expect("general.mod_key", "\"Alt\"")
        }
        .await;
        t.check("drop-down writes an enumeration value", r);

        let r = match row_for(&w, "events.lid_close").and_then(|row| find::<gtk::Entry>(&row, |_| true)) {
            Some(entry) => {
                entry.set_text("loginctl lock-session");
                settle().await;
                t.expect("events.lid_close", "\"loginctl lock-session\"")
            }
            None => Err("no text entry".into()),
        };
        t.check("text entry writes a string", r);

        let r = match row_for(&w, "general.show_cheatsheet").and_then(|row| button(&row, &tr("Reset to default"))) {
            Some(reset) => {
                reset.emit_clicked();
                settle().await;
                if current(&t.ctx, &key_path("general.show_cheatsheet")).is_set {
                    Err("still set".into())
                } else {
                    Ok(())
                }
            }
            None => Err("no reset button".into()),
        };
        t.check("reset removes the setting", r);

        t.open("layout").await;
        let spin = find::<adw::SpinRow>(&w, |row| row.tooltip_text().is_some_and(|p| !p.contains(['"', '[', '<'])));
        let r = match spin {
            Some(row) => {
                let path = row.tooltip_text().unwrap().to_string();
                let target = (row.value() + row.adjustment().step_increment()).min(row.adjustment().upper());
                row.set_value(target);
                settle().await;
                let got = current(&t.ctx, &key_path(&path)).value;
                let number = got.as_ref().and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
                match number {
                    Some(n) if (n - target).abs() < 1e-9 => Ok(()),
                    _ => Err(format!("{path} is {got:?}, expected {target}")),
                }
            }
            None => Err("no spin row".into()),
        };
        t.check("spin row writes a number", r);

        t.open("colors").await;
        let color = find::<adw::ActionRow>(&w, |row| find::<gtk::ColorDialogButton>(row, |_| true).is_some());
        let r = match color.as_ref().and_then(|row| Some((row.tooltip_text()?, find::<gtk::Entry>(row, |_| true)?))) {
            Some((path, entry)) => {
                entry.set_text("#123456ff");
                settle().await;
                t.expect(&path, "\"#123456ff\"")
            }
            None => Err("no color row".into()),
        };
        t.check("color entry writes a color", r);

        t.open("advanced").await;
        let r = async {
            let row = row_for(&w, "drm.ignored_devices").and_downcast::<adw::ActionRow>().ok_or("no list row")?;
            adw::prelude::ActionRowExt::activate(&row);
            settle().await;
            let dialog = find::<adw::Dialog>(&w, |_| true).ok_or("no list dialog")?;
            button(&dialog, &tr("Add")).ok_or("no add button")?.emit_clicked();
            settle().await;
            find::<adw::EntryRow>(&dialog, |_| true).ok_or("no list entry")?.set_text("/dev/dri/card9");
            button(&dialog, &tr("Apply")).ok_or("no apply button")?.emit_clicked();
            settle().await;
            t.expect("drm.ignored_devices", "[\"/dev/dri/card9\"]")
        }
        .await;
        t.check("list dialog writes an array", r);

        t.open("window_rules").await;
        let before = t.rules();
        let r = match button(&w, &tr("Add rule")) {
            Some(add) => {
                add.emit_clicked();
                settle().await;
                if t.rules() == before + 1 { Ok(()) } else { Err(format!("{} rules, expected {}", t.rules(), before + 1)) }
            }
            None => Err("no add button".into()),
        };
        t.check("add rule appends an entry", r);

        t.open("keybinds").await;
        let before = t.shortcuts().len();
        let r = match button(&w, &tr("Delete")) {
            Some(delete) => {
                delete.emit_clicked();
                settle().await;
                let after = t.shortcuts().len();
                if after + 1 == before { Ok(()) } else { Err(format!("{after} shortcuts, expected {}", before - 1)) }
            }
            None => Err("no delete button".into()),
        };
        t.check("delete removes a shortcut", r);

        let root = t.ctx.state.borrow().session.root().to_path_buf();
        let r = async {
            button(&w, &tr("Save")).ok_or("no enabled save button")?.emit_clicked();
            settle().await;
            // Without umbriel (or with warnings) saving asks first.
            if let Some(dialog) = find::<adw::AlertDialog>(&w, |_| true) {
                if !dialog.has_response("save") {
                    return Err(format!("saving refused: {}", dialog.body()));
                }
                dialog.emit_by_name::<()>("response", &[&"save"]);
                settle().await;
            }
            if t.ctx.state.borrow().session.is_dirty() {
                return Err("still unsaved".into());
            }
            let text = std::fs::read_to_string(&root).map_err(|e| e.to_string())?;
            let saved = text.parse::<toml_edit::DocumentMut>().map_err(|e| e.to_string())?;
            match saved.get("general").and_then(|g| g.get("mod_key")).and_then(|v| v.as_value()) {
                Some(Value::String(s)) if s.value() == "Alt" => Ok(()),
                other => Err(format!("general.mod_key on disk is {other:?}")),
            }
        }
        .await;
        t.check("save writes the file", r);

        println!("{} failed", t.failures);
        std::process::exit(if t.failures == 0 { 0 } else { 1 });
    });
}
