//! Checks without a terminal. `--dump DIR` renders every page (and the dialogs) to text files;
//! `--self-test` presses keys the way a user would and checks what reaches the configuration.
//! The self-test saves, so run it on a scratch copy of a configuration.

use crate::app::{App, Row};
use crate::view;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use umbriel_config_core::KeySegment;
use umbriel_settings_model::i18n;
use unicode_width::UnicodeWidthStr;

const WIDTH: u16 = 110;

fn render(app: &App, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, height)).expect("test terminal");
    terminal.draw(|frame| view::draw(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        let mut line = String::new();
        let mut skip = 0;
        for x in 0..WIDTH {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let symbol = buffer[(x, y)].symbol();
            line.push_str(symbol);
            skip = UnicodeWidthStr::width(symbol).saturating_sub(1);
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn press(app: &mut App, code: KeyCode) {
    app.handle(KeyEvent::new(code, KeyModifiers::NONE));
}

fn ctrl(app: &mut App, c: char) {
    app.handle(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

fn type_text(app: &mut App, text: &str) {
    text.chars().for_each(|c| press(app, KeyCode::Char(c)));
}

pub fn dump(app: &mut App, dir: &Path) -> ExitCode {
    if let Err(e) = fs::create_dir_all(dir) {
        eprintln!("{}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    let mut files = Vec::new();
    for index in 0..app.pages().len() {
        app.open_page(index);
        app.focus = crate::app::Focus::Settings;
        let id = app.pages()[index].id.clone();
        let lines: u16 = app.rows.iter().map(|r| if matches!(r, Row::Header(_)) { 2 } else { 1 }).sum();
        files.push((format!("{:02}-{id}.txt", index + 1), render(app, 40)));
        files.push((format!("{:02}-{id}-full.txt", index + 1), render(app, lines + 10)));
    }
    // The dialogs, over the first page.
    app.open_page(0);
    app.focus = crate::app::Focus::Settings;
    app.help = true;
    files.push(("dialog-help.txt".into(), render(app, 40)));
    app.help = false;
    press(app, KeyCode::Char('/'));
    type_text(app, "gap");
    files.push(("dialog-search.txt".into(), render(app, 40)));
    press(app, KeyCode::Esc);
    if let Some(index) = app.pages().iter().position(|p| p.id == "keybinds") {
        app.open_page(index);
        if let Some(row) = app.rows.iter().position(|r| matches!(r, Row::Keybind { .. })) {
            app.cursor = row;
            app.focus = crate::app::Focus::Settings;
            press(app, KeyCode::Enter);
            files.push(("dialog-shortcut.txt".into(), render(app, 40)));
            press(app, KeyCode::Esc);
        }
    }
    for (name, text) in files {
        let file = dir.join(name);
        match fs::write(&file, text) {
            Ok(()) => println!("{}", file.display()),
            Err(e) => eprintln!("{}: {e}", file.display()),
        }
    }
    ExitCode::SUCCESS
}

fn key_path(dotted: &str) -> Vec<KeySegment> {
    dotted.split('.').map(|k| KeySegment::Key(k.to_owned())).collect()
}

struct Test {
    app: App,
    failures: usize,
}

impl Test {
    fn check(&mut self, name: &str, result: Result<(), String>) {
        // Leave any dialog a failed step left open.
        self.app.input = None;
        self.app.pick = None;
        self.app.form = None;
        self.app.confirm = None;
        match result {
            Ok(()) => println!("ok    {name}"),
            Err(e) => {
                self.failures += 1;
                println!("FAIL  {name}: {e}");
            }
        }
    }

    fn page(&mut self, id: &str) {
        let index = self.app.pages().iter().position(|p| p.id == id).expect("page id");
        self.app.open_page(index);
        self.app.focus = crate::app::Focus::Settings;
    }

    fn go(&mut self, page: &str, path: &str) -> Result<(), String> {
        self.page(page);
        if self.app.select(&key_path(path)) { Ok(()) } else { Err(format!("no row for {path}")) }
    }

    fn value(&self, path: &str) -> Option<String> {
        self.app.state.current(&key_path(path)).value.map(|v| v.to_string().trim().to_owned())
    }

    fn expect(&self, path: &str, wanted: &str) -> Result<(), String> {
        match self.value(path) {
            Some(v) if v == wanted => Ok(()),
            other => Err(format!("{path} is {other:?}, expected {wanted}")),
        }
    }

    fn count(&self, test: impl Fn(&Row) -> bool) -> usize {
        self.app.rows.iter().filter(|r| test(r)).count()
    }

    fn to_row(&mut self, test: impl Fn(&Row) -> bool) -> Result<(), String> {
        let index = self.app.rows.iter().position(test).ok_or("no such row")?;
        self.app.cursor = index;
        Ok(())
    }

    /// Replaces the text in the open input and submits it.
    fn enter_text(&mut self, text: &str) {
        ctrl(&mut self.app, 'u');
        type_text(&mut self.app, text);
        press(&mut self.app, KeyCode::Enter);
    }
}

pub fn self_test(app: App) -> ExitCode {
    // Keep the language preference written by `L` away from the real one.
    std::env::set_var("XDG_CONFIG_HOME", std::env::temp_dir().join("umbriel-settings-tui-self-test"));
    let mut t = Test { app, failures: 0 };

    let r = t.go("general", "general.show_cheatsheet").and_then(|()| {
        let before = t.value("general.show_cheatsheet") == Some("true".into());
        press(&mut t.app, KeyCode::Enter);
        t.expect("general.show_cheatsheet", &(!before).to_string())
    });
    t.check("Enter switches a boolean", r);

    let r = t.go("general", "general.mod_key").and_then(|()| {
        press(&mut t.app, KeyCode::Enter);
        type_text(&mut t.app, "alt");
        press(&mut t.app, KeyCode::Enter);
        t.expect("general.mod_key", "\"Alt\"")
    });
    t.check("choice list writes an enumeration value", r);

    let r = t.go("general", "events.lid_close").and_then(|()| {
        press(&mut t.app, KeyCode::Enter);
        t.enter_text("loginctl lock-session");
        t.expect("events.lid_close", "\"loginctl lock-session\"")
    });
    t.check("text input writes a string", r);

    let r = t.go("general", "general.show_cheatsheet").and_then(|()| {
        press(&mut t.app, KeyCode::Char('d'));
        if t.app.state.current(&key_path("general.show_cheatsheet")).is_set { Err("still set".into()) } else { Ok(()) }
    });
    t.check("d resets a setting", r);

    t.page("layout");
    let number = t.app.rows.iter().position(|r| {
        matches!(r, Row::Setting { entry, path, .. } if matches!(entry.kind.as_str(), "int" | "float") && path.len() == 2)
    });
    let r = match number {
        Some(index) => {
            t.app.cursor = index;
            let path = t.app.rows[index].path().unwrap().to_vec();
            let read = |t: &Test| t.app.state.current(&path).value.and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
            let before = read(&t).unwrap_or(0.0);
            press(&mut t.app, KeyCode::Char('+'));
            let after = read(&t).unwrap_or(0.0);
            press(&mut t.app, KeyCode::Enter);
            t.enter_text("abc");
            let rejected = t.app.input.as_ref().is_some_and(|i| i.error.is_some());
            press(&mut t.app, KeyCode::Esc);
            match (after > before, rejected) {
                (true, true) => Ok(()),
                (false, _) => Err(format!("{before} → {after}")),
                (_, false) => Err("text accepted as a number".into()),
            }
        }
        None => Err("no number row".into()),
    };
    t.check("+ adjusts a number and text is refused", r);

    t.page("colors");
    let r = t.to_row(|r| matches!(r, Row::Setting { entry, .. } if entry.kind == "color")).and_then(|()| {
        let path = umbriel_config_core::format_path(t.app.current_row().and_then(Row::path).unwrap());
        press(&mut t.app, KeyCode::Enter);
        t.enter_text("#123456ff");
        t.expect(&path, "\"#123456ff\"")
    });
    t.check("color input writes a color", r);

    let r = t.go("advanced", "drm.ignored_devices").and_then(|()| {
        press(&mut t.app, KeyCode::Enter);
        t.enter_text("[\"/dev/dri/card9\"]");
        t.expect("drm.ignored_devices", "[\"/dev/dri/card9\"]")
    });
    t.check("list input writes an array", r);

    t.page("window_rules");
    let before = t.count(|r| matches!(r, Row::Member { .. }));
    let r = t.to_row(|r| matches!(r, Row::AddMember { .. })).and_then(|()| {
        press(&mut t.app, KeyCode::Enter);
        let after = t.count(|r| matches!(r, Row::Member { .. }));
        if after == before + 1 { Ok(()) } else { Err(format!("{after} rules, expected {}", before + 1)) }
    });
    t.check("add rule appends an entry", r);

    t.page("outputs");
    let r = t.to_row(|r| matches!(r, Row::AddMember { .. })).and_then(|()| {
        press(&mut t.app, KeyCode::Enter);
        t.enter_text("HDMI-A-1");
        let added = t.app.state.leaves().iter().any(|l| l.starts_with(&key_path("output.HDMI-A-1")));
        if added { Ok(()) } else { Err("no output.HDMI-A-1 settings".into()) }
    });
    t.check("add display creates a named entry", r);

    t.page("keybinds");
    let before = t.count(|r| matches!(r, Row::Keybind { .. }));
    let r = t.to_row(|r| matches!(r, Row::Keybind { .. })).and_then(|()| {
        press(&mut t.app, KeyCode::Char('d'));
        let after = t.count(|r| matches!(r, Row::Keybind { .. }));
        if after + 1 == before { Ok(()) } else { Err(format!("{after} shortcuts, expected {}", before - 1)) }
    });
    t.check("d deletes a shortcut", r);

    let r = t.to_row(|r| matches!(r, Row::AddKeybind)).and_then(|()| {
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Enter);
        t.enter_text("Mod+F12");
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
        type_text(&mut t.app, "spawn");
        let pick = t.app.pick.as_mut().ok_or("no action list")?;
        pick.selected = pick.visible().iter().position(|o| o.value == "spawn").ok_or("no spawn action")?;
        press(&mut t.app, KeyCode::Enter);
        press(&mut t.app, KeyCode::Down);
        press(&mut t.app, KeyCode::Enter);
        t.enter_text("foot");
        ctrl(&mut t.app, 's');
        let path = [KeySegment::Key("keybinds".into()), KeySegment::Key("Mod+F12".into())];
        match t.app.state.current(&path).value {
            Some(v) if v.as_str() == Some("spawn foot") => Ok(()),
            other => Err(format!("binding is {other:?}")),
        }
    });
    t.check("shortcut form adds a binding", r);

    t.page("general");
    press(&mut t.app, KeyCode::Char('/'));
    type_text(&mut t.app, "lid_close");
    press(&mut t.app, KeyCode::Enter);
    let at = t.app.current_row().and_then(Row::path).map(umbriel_config_core::format_path);
    let r = if at.as_deref() == Some("events.lid_close") { Ok(()) } else { Err(format!("landed on {at:?}")) };
    t.check("search jumps to the setting", r);

    let before = i18n::language();
    press(&mut t.app, KeyCode::Char('L'));
    let switched = i18n::language() != before;
    press(&mut t.app, KeyCode::Char('L'));
    t.check("L switches the language", if switched && i18n::language() == before { Ok(()) } else { Err("language unchanged".into()) });

    let root = t.app.state.session.root().to_path_buf();
    ctrl(&mut t.app, 's');
    if t.app.confirm.as_ref().is_some_and(|c| c.after.is_some()) {
        press(&mut t.app, KeyCode::Char('y'));
    }
    let r = if t.app.dirty() {
        Err(format!("still unsaved: {:?}", t.app.message))
    } else {
        fs::read_to_string(&root).map_err(|e| e.to_string()).and_then(|text| {
            if text.contains("mod_key = \"Alt\"") && text.contains("\"Mod+F12\" = \"spawn foot\"") {
                Ok(())
            } else {
                Err("changes missing from the saved file".into())
            }
        })
    };
    t.check("Ctrl+S writes the file", r);

    println!("{} failed", t.failures);
    if t.failures == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
