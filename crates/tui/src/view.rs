//! Drawing. Colors are the terminal's own palette (named ANSI colors), so the interface
//! follows the terminal theme.

use crate::app::{App, Focus, Form, Row, FORM_FIELDS};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use toml_edit::Value;
use umbriel_config_core::format_path;
use umbriel_config_core::schema::OptionEntry;
use umbriel_settings_model::i18n::{tr, trf};
use umbriel_settings_model::keybinds::{describe, pretty_chord};
use umbriel_settings_model::meta::{Item, Restart};
use umbriel_settings_model::values::{display_name, literal};
use unicode_width::UnicodeWidthStr;

const ACCENT: Color = Color::Cyan;

fn dim() -> Style {
    Style::new().fg(Color::DarkGray)
}

fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Cuts `text` to at most `max` columns, marking the cut with an ellipsis.
fn fit(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    for c in text.chars() {
        if width(&out) + width(c.encode_utf8(&mut [0; 4])) + 1 > max {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

pub fn draw(frame: &mut Frame, app: &App) {
    let [top, body, detail, bottom] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(5), Constraint::Length(5), Constraint::Length(1)]).areas(frame.area());
    title_bar(frame, app, top);
    let sidebar_width = app.pages().iter().map(|p| width(&tr(&p.title))).max().unwrap_or(10) as u16 + 6;
    let [pages, settings] = Layout::horizontal([Constraint::Length(sidebar_width.clamp(16, 30)), Constraint::Min(20)]).areas(body);
    page_list(frame, app, pages);
    setting_list(frame, app, settings);
    details(frame, app, detail);
    hints(frame, app, bottom);

    if let Some(form) = &app.form {
        form_popup(frame, app, form);
    }
    if let Some(search) = &app.search {
        let area = popup(frame.area(), 70, 20);
        let mut lines = vec![Line::from(vec![Span::styled("/ ", Style::new().fg(ACCENT)), Span::raw(&search.query)]), Line::raw("")];
        if !search.query.trim().is_empty() && search.hits.is_empty() {
            lines.push(Line::styled(tr("No matching settings"), dim()));
        }
        let visible = area.height.saturating_sub(4) as usize;
        let first = search.selected.saturating_sub(visible.saturating_sub(1));
        for (i, hit) in search.hits.iter().enumerate().skip(first).take(visible) {
            let style = if i == search.selected { Style::new().reversed() } else { Style::new() };
            lines.push(Line::from(vec![Span::styled(hit.label.clone(), style), Span::styled(format!("  {}", hit.place), dim())]));
        }
        show(frame, area, &tr("Search all settings"), lines);
        frame.set_cursor_position(Position::new(area.x + 3 + width(&search.query) as u16, area.y + 1));
    }
    if let Some(pick) = &app.pick {
        let area = popup(frame.area(), 70, 22);
        let mut lines = vec![Line::from(vec![Span::styled("> ", Style::new().fg(ACCENT)), Span::raw(&pick.filter)]), Line::raw("")];
        let options = pick.visible();
        let visible = area.height.saturating_sub(4) as usize;
        let first = pick.selected.saturating_sub(visible.saturating_sub(1));
        for (i, option) in options.iter().enumerate().skip(first).take(visible) {
            let style = if i == pick.selected { Style::new().reversed() } else { Style::new() };
            let mut spans = vec![Span::styled(option.label.clone(), style)];
            if !option.detail.is_empty() {
                spans.push(Span::styled(format!("  {}", option.detail), dim()));
            }
            lines.push(Line::from(spans));
        }
        show(frame, area, &pick.title, lines);
        frame.set_cursor_position(Position::new(area.x + 3 + width(&pick.filter) as u16, area.y + 1));
    }
    if let Some(input) = &app.input {
        let area = popup(frame.area(), 70, 6);
        let mut lines = vec![Line::raw(input.text.clone())];
        if let Some(e) = &input.error {
            lines.push(Line::styled(e.clone(), Style::new().fg(Color::Red)));
        }
        show(frame, area, &input.title, lines);
        let before: String = input.text.chars().take(input.cursor).collect();
        frame.set_cursor_position(Position::new(area.x + 1 + width(&before) as u16, area.y + 1));
    }
    if let Some(confirm) = &app.confirm {
        let height = (confirm.body.len() as u16 + 5).min(frame.area().height);
        let area = popup(frame.area(), 70, height);
        let mut lines: Vec<Line> = confirm.body.iter().map(|l| Line::raw(l.clone())).collect();
        lines.push(Line::raw(""));
        let answer = if confirm.after.is_some() { tr("y: yes   n: no") } else { tr("Press any key") };
        lines.push(Line::styled(answer, Style::new().fg(ACCENT)));
        show(frame, area, &confirm.title, lines);
    }
    if app.help {
        help(frame);
    }
}

/// A path as people write it: `~` for the home directory, no Windows verbatim prefix.
fn short_path(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    let text = text.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(text);
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && text.starts_with(&home) => format!("~{}", &text[home.len()..]),
        _ => text,
    }
}

fn title_bar(frame: &mut Frame, app: &App, area: Rect) {
    let root = short_path(app.state.session.root());
    let mut spans = vec![Span::styled(format!(" {} ", tr("Umbriel Settings")), Style::new().fg(Color::Black).bg(ACCENT).bold()), Span::styled(format!(" {root}"), dim())];
    let changes = app.state.session.changes();
    if !changes.is_empty() {
        let names: Vec<String> = changes.iter().map(|(f, _, _)| display_name(f)).collect();
        spans.push(Span::styled(format!("  ● {}", trf("Unsaved changes in {}", &[&names.join(", ")])), Style::new().fg(Color::Yellow)));
    }
    if app.state.backend.is_none() {
        spans.push(Span::styled(format!("  {}", tr("umbriel was not found")), dim()));
    }
    frame.render_widget(Line::from(spans), area);
}

fn page_list(frame: &mut Frame, app: &App, area: Rect) {
    let items: Vec<ListItem> = app.pages().iter().map(|p| ListItem::new(format!(" {}", tr(&p.title)))).collect();
    let highlight = if app.focus == Focus::Pages { Style::new().fg(Color::Black).bg(ACCENT) } else { Style::new().fg(ACCENT).bold() };
    let list = List::new(items).block(Block::new().borders(Borders::RIGHT).border_style(dim())).highlight_style(highlight);
    let mut state = ListState::default().with_selected(Some(app.page));
    frame.render_stateful_widget(list, area, &mut state);
}

fn setting_list(frame: &mut Frame, app: &App, area: Rect) {
    let inner = area.inner(ratatui::layout::Margin { horizontal: 1, vertical: 0 });
    let w = inner.width as usize;
    let items: Vec<ListItem> = app.rows.iter().enumerate().map(|(i, row)| ListItem::new(row_text(app, row, w, i == 0))).collect();
    let highlight = if app.focus == Focus::Settings { Style::new().bg(Color::DarkGray) } else { Style::new() };
    let list = List::new(items).highlight_style(highlight);
    let mut state = ListState::default().with_selected(Some(app.cursor));
    frame.render_stateful_widget(list, inner, &mut state);
}

/// A label on the left and a value on the right.
fn spread(indent: usize, label: Span<'static>, value: Vec<Span<'static>>, w: usize) -> Line<'static> {
    let value_width: usize = value.iter().map(|s| width(&s.content)).sum();
    let room = w.saturating_sub(indent + value_width + 2);
    let label = Span::styled(fit(&label.content, room), label.style);
    let gap = w.saturating_sub(indent + width(&label.content) + value_width).max(1);
    let mut spans = vec![Span::raw(" ".repeat(indent)), label, Span::raw(" ".repeat(gap))];
    spans.extend(value);
    Line::from(spans)
}

fn row_text(app: &App, row: &Row, w: usize, first: bool) -> Text<'static> {
    match row {
        Row::Header(title) => {
            let line = Line::styled(title.clone(), Style::new().fg(ACCENT).bold());
            if first { Text::from(line) } else { Text::from(vec![Line::raw(""), line]) }
        }
        Row::Note(text) => Text::from(Line::styled(fit(text, w), dim())),
        Row::Empty => Text::from(Line::styled(format!("  {}", tr("Nothing configured yet")), dim())),
        Row::Setting { path, entry, item, nested, context, .. } => {
            let label = match item {
                Some(item) => tr(&item.label),
                None => path.last().map(|s| format_path(std::slice::from_ref(s))).unwrap_or_default(),
            };
            let mut value = value_spans(app, path, entry, item.as_ref());
            let current = app.state.current(path);
            if let Some(file) = current.from_include.filter(|f| Some(f) != context.as_ref()) {
                value.push(Span::styled(format!("  ‹{file}›"), dim()));
            }
            Text::from(spread(if *nested { 4 } else { 2 }, Span::raw(label), value, w))
        }
        Row::Member { title, origin, .. } => {
            let mut spans = vec![Span::raw("  ▾ "), Span::styled(title.clone(), Style::new().bold())];
            if let Some(file) = origin {
                spans.push(Span::styled(format!("  {}", trf("Defined in {}", &[file])), dim()));
            }
            Text::from(Line::from(spans))
        }
        Row::AddSetting { .. } => Text::from(Line::styled(format!("    + {}", tr("Add a setting")), Style::new().fg(ACCENT))),
        Row::AddMember { kind, .. } => {
            let label = if *kind == umbriel_settings_model::meta::GroupKind::Records { tr("Add rule") } else { tr("Add") };
            Text::from(Line::styled(format!("  + {label}"), Style::new().fg(ACCENT)))
        }
        Row::AddMapEntry { .. } => Text::from(Line::styled(format!("  + {}", tr("Add")), Style::new().fg(ACCENT))),
        Row::AddKeybind => Text::from(Line::styled(format!("  + {}", tr("Add shortcut")), Style::new().fg(ACCENT))),
        Row::Keybind { chord, binding, origin } => {
            let summary = describe(&app.state.actions, &binding.action);
            let mut value = vec![Span::raw(binding.action.clone())];
            if let Some(file) = origin {
                value.push(Span::styled(format!("  ‹{file}›"), dim()));
            }
            let keys = Span::styled(pretty_chord(chord), Style::new().bold());
            let label_width = (w / 3).max(width(&keys.content).min(w / 2));
            let mut line = spread(2, keys, Vec::new(), label_width + 2);
            line.spans.push(Span::styled(fit(&summary, w.saturating_sub(label_width + 4 + width(&binding.action))), dim()));
            let used: usize = line.spans.iter().map(|s| width(&s.content)).sum();
            let action_width: usize = value.iter().map(|s| width(&s.content)).sum();
            line.spans.push(Span::raw(" ".repeat(w.saturating_sub(used + action_width).max(1))));
            line.spans.extend(value);
            Text::from(line)
        }
    }
}

fn value_spans(app: &App, path: &[umbriel_config_core::KeySegment], entry: &OptionEntry, item: Option<&Item>) -> Vec<Span<'static>> {
    let current = app.state.current(path);
    let Some(value) = current.value else { return vec![Span::styled(tr("Not set"), dim())] };
    let base = if current.is_set { Style::new() } else { dim() };
    match (entry.kind.as_str(), &value) {
        ("bool", Value::Boolean(b)) => {
            if *b.value() {
                vec![Span::styled("[✓]", if current.is_set { Style::new().fg(ACCENT).bold() } else { dim() })]
            } else {
                vec![Span::styled("[ ]", base)]
            }
        }
        ("enum", Value::String(s)) => {
            let label = item.and_then(|i| i.value_labels.get(s.value())).map(|l| tr(l)).unwrap_or_else(|| s.value().clone());
            vec![Span::styled(format!("{label} ▾"), base)]
        }
        ("color", Value::String(s)) => {
            let hex = s.value().trim_start_matches('#');
            let channel = |i: usize| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
            vec![Span::styled("██", Style::new().fg(Color::Rgb(channel(0), channel(2), channel(4)))), Span::styled(format!(" {}", s.value()), base)]
        }
        (_, Value::String(s)) if s.value().is_empty() => vec![Span::styled(tr("Empty"), dim())],
        (_, Value::String(s)) => vec![Span::styled(fit(s.value(), 40), base)],
        _ => {
            let mut text = literal(&value);
            if let Some(unit) = item.and_then(|i| i.unit.as_deref()) {
                text.push(' ');
                text.push_str(unit);
            }
            vec![Span::styled(fit(&text, 40), base)]
        }
    }
}

fn details(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::new().borders(Borders::TOP).border_style(dim());
    let mut lines: Vec<Line> = Vec::new();
    match app.current_row() {
        Some(Row::Setting { path, entry, item, .. }) => {
            if let Some(d) = item.as_ref().and_then(|i| i.description.as_deref()) {
                lines.push(Line::raw(tr(d)));
            }
            match item.as_ref().and_then(|i| i.restart) {
                Some(Restart::Restart) => lines.push(Line::styled(tr("Takes effect after umbriel is restarted."), Style::new().fg(Color::Yellow))),
                Some(Restart::NextStart) => lines.push(Line::styled(tr("Takes effect the next time umbriel starts."), Style::new().fg(Color::Yellow))),
                None => {}
            }
            let mut facts = vec![format_path(path), entry.kind.clone()];
            match (entry.min, entry.max) {
                (Some(min), Some(max)) => facts.push(format!("{min} – {max}")),
                (Some(min), None) => facts.push(format!("≥ {min}")),
                (None, Some(max)) => facts.push(format!("≤ {max}")),
                _ => {}
            }
            if let Some(default) = &entry.default {
                facts.push(trf("Default: {}", &[&default.to_string()]));
            }
            let current = app.state.current(path);
            if let Some(file) = current.from_include {
                facts.push(trf("Set in {}", &[&file]));
            }
            lines.push(Line::styled(facts.join(" · "), dim()));
        }
        Some(Row::Keybind { binding, origin, .. }) => {
            lines.push(Line::raw(describe(&app.state.actions, &binding.action)));
            let mut facts = vec![binding.action.clone()];
            if !binding.release.is_empty() {
                facts.push(format!("{} {}", tr("On release:"), binding.release));
            }
            if let Some(file) = origin {
                facts.push(trf("Set in {}", &[file]));
            }
            lines.push(Line::styled(facts.join(" · "), dim()));
        }
        Some(Row::Member { origin: Some(file), .. }) => lines.push(Line::styled(trf("Defined in {}", &[file]), dim())),
        _ => {}
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), area);
}

fn hints(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(message) = &app.message {
        frame.render_widget(Line::styled(format!(" {message}"), Style::new().fg(Color::Yellow)), area);
        return;
    }
    let text = if app.input.is_some() {
        tr("Enter: apply   Esc: cancel   Ctrl+U: clear")
    } else if app.pick.is_some() {
        tr("Type to filter   ↑↓: choose   Enter: select   Esc: cancel")
    } else if app.search.is_some() {
        tr("Type to search   ↑↓: choose   Enter: go   Esc: close")
    } else if app.form.is_some() {
        tr("↑↓: field   Enter: edit or switch   Ctrl+S: keep this shortcut   Esc: cancel")
    } else if app.focus == Focus::Pages {
        tr("↑↓: page   Enter: open   /: search   Ctrl+S: save   L: language   ?: help   q: quit")
    } else {
        tr("↑↓: move   Enter: change   +/-: adjust   d: reset   /: search   Ctrl+S: save   u: revert   ?: help")
    };
    frame.render_widget(Line::styled(format!(" {text}"), dim()), area);
}

fn form_popup(frame: &mut Frame, app: &App, form: &Form) {
    let area = popup(frame.area(), 72, FORM_FIELDS.len() as u16 + 5);
    let label_width = FORM_FIELDS.iter().map(|f| width(&tr(f))).max().unwrap_or(10);
    let mut lines = Vec::new();
    for (i, field) in FORM_FIELDS.iter().enumerate() {
        let label = tr(field);
        let pad = " ".repeat(label_width - width(&label) + 2);
        let value = match form.flag(i) {
            Some(true) => "[✓]".to_owned(),
            Some(false) => "[ ]".to_owned(),
            None => form.text(i),
        };
        let style = if i == form.field { Style::new().reversed() } else { Style::new() };
        let mut spans = vec![Span::styled(format!("{label}{pad}"), style), Span::raw(value)];
        if i == 1 {
            let summary = describe(&app.state.actions, &form.action);
            if !summary.is_empty() {
                spans.push(Span::styled(format!("  {summary}"), dim()));
            }
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(tr("Keys, e.g. Mod+Shift+Q or Mod+WheelUp"), dim()));
    let title = if form.old.is_some() { tr("Edit Shortcut") } else { tr("Add Shortcut") };
    show(frame, area, &title, lines);
}

fn help(frame: &mut Frame) {
    let rows = [
        ("Tab", "Switch between the page list and the settings"),
        ("↑↓ j k", "Move"),
        ("Enter / Space", "Change the setting: switch, choose or type a value"),
        ("+ -", "Adjust a number"),
        ("d / Delete", "Reset to default, or delete an entry"),
        ("/", "Search all settings"),
        ("Ctrl+S / w", "Check the configuration with umbriel and write it"),
        ("u", "Discard unsaved changes"),
        ("L", "Switch between English and Chinese"),
        ("q / Esc", "Quit"),
    ];
    let area = popup(frame.area(), 72, rows.len() as u16 + 4);
    let lines = rows
        .iter()
        .map(|(keys, what)| Line::from(vec![Span::styled(format!("{keys:<16}"), Style::new().fg(ACCENT)), Span::raw(tr(what))]))
        .collect();
    show(frame, area, &tr("Keys"), lines);
}

fn popup(area: Rect, columns: u16, rows: u16) -> Rect {
    let w = columns.min(area.width.saturating_sub(4)).max(20.min(area.width));
    let h = rows.min(area.height.saturating_sub(2)).max(3.min(area.height));
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 3, w, h)
}

fn show(frame: &mut Frame, area: Rect, title: &str, lines: Vec<Line>) {
    frame.render_widget(Clear, area);
    let block = Block::bordered().title(Span::styled(format!(" {title} "), Style::new().fg(ACCENT).bold())).border_style(Style::new().fg(ACCENT));
    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), area);
}
