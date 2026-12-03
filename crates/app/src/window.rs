//! The main window: page sidebar with search, page content, save/revert and status banner.

use crate::app::{display_name, Ctx};
use crate::i18n::{self, tr, trf, Language};
use crate::meta::{GroupKind, Page};
use crate::pages;
use crate::prefs;
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use umbriel_config_core::backend::Umbriel;
use umbriel_config_core::commit;

struct Ui {
    window: adw::ApplicationWindow,
    sidebar: gtk::ListBox,
    search: gtk::SearchEntry,
    content: adw::NavigationPage,
    page_holder: adw::Bin,
    save: gtk::Button,
    revert: gtk::Button,
    banner: adw::Banner,
    current: Cell<usize>,
    /// The key to focus once the page is built (from a search result).
    focus: RefCell<Option<String>>,
}

pub fn build(app: &adw::Application, ctx: &Ctx, toasts: &adw::ToastOverlay, screenshot: Option<PathBuf>, self_test: bool) {
    let window = adw::ApplicationWindow::builder().application(app).default_width(1100).default_height(760).build();
    window.set_size_request(360, 400);

    let sidebar = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
    let search = gtk::SearchEntry::builder().margin_start(12).margin_end(12).margin_bottom(6).build();
    let sidebar_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar_box.append(&search);
    sidebar_box.append(&gtk::ScrolledWindow::builder().child(&sidebar).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build());
    let sidebar_header = adw::HeaderBar::new();
    let menu = gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&app_menu()).build();
    sidebar_header.pack_end(&menu);
    let sidebar_toolbar = adw::ToolbarView::new();
    sidebar_toolbar.add_top_bar(&sidebar_header);
    sidebar_toolbar.set_content(Some(&sidebar_box));
    let sidebar_page = adw::NavigationPage::builder().child(&sidebar_toolbar).build();

    let save = gtk::Button::builder().css_classes(["suggested-action"]).sensitive(false).build();
    let revert = gtk::Button::builder().sensitive(false).build();
    let content_header = adw::HeaderBar::new();
    content_header.pack_start(&revert);
    content_header.pack_end(&save);
    let banner = adw::Banner::new("");
    let page_holder = adw::Bin::new();
    let content_toolbar = adw::ToolbarView::new();
    content_toolbar.add_top_bar(&content_header);
    content_toolbar.add_top_bar(&banner);
    content_toolbar.set_content(Some(&page_holder));
    let content = adw::NavigationPage::builder().child(&content_toolbar).build();

    let split = adw::NavigationSplitView::builder().sidebar(&sidebar_page).content(&content).min_sidebar_width(240.0).build();
    toasts.set_child(Some(&split));
    window.set_content(Some(toasts));

    // Collapse the sidebar on narrow windows.
    let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 640.0, adw::LengthUnit::Sp));
    breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(breakpoint);

    let ui = Rc::new(Ui {
        window: window.clone(),
        sidebar,
        search,
        content,
        page_holder,
        save,
        revert,
        banner,
        current: Cell::new(0),
        focus: RefCell::new(None),
    });
    install_actions(app, ctx, &ui);
    fill_sidebar(ctx, &ui);
    relabel(ctx, &ui);

    {
        let (ctx, ui2) = (ctx.clone(), ui.clone());
        ui.sidebar.connect_row_selected(move |_, row| {
            if let Some(row) = row {
                ui2.current.set(row.index() as usize);
                show_page(&ctx, &ui2);
                if let Some(split) = ui2.content.parent().and_then(|p| p.ancestor(adw::NavigationSplitView::static_type())).and_downcast::<adw::NavigationSplitView>() {
                    split.set_show_content(true);
                }
            }
        });
    }
    {
        let (ctx, ui2) = (ctx.clone(), ui.clone());
        ui.search.connect_search_changed(move |search| {
            if search.text().is_empty() {
                show_page(&ctx, &ui2);
            } else {
                show_search(&ctx, &ui2, &search.text());
            }
        });
    }
    {
        let (ctx2, ui2) = (ctx.clone(), ui.clone());
        ctx.connect_rebuild(move || show_page(&ctx2, &ui2));
        let (ctx2, ui2) = (ctx.clone(), ui.clone());
        ctx.connect_changed(move || update_status(&ctx2, &ui2));
    }
    {
        let (ctx2, ui2) = (ctx.clone(), ui.clone());
        ui.save.connect_clicked(move |_| save_config(&ctx2, &ui2));
        let (ctx, ui2) = (ctx.clone(), ui.clone());
        ui.revert.connect_clicked(move |_| {
            let result = ctx.state.borrow_mut().session.revert();
            if let Err(e) = result {
                ctx.toast(&e);
            }
            show_page(&ctx, &ui2);
            update_status(&ctx, &ui2);
        });
    }
    if let Some(row) = ui.sidebar.row_at_index(0) {
        ui.sidebar.select_row(Some(&row));
    }
    update_status(ctx, &ui);
    window.present();
    if let Some(dir) = screenshot {
        crate::shot::run(ctx.clone(), ui.window.clone(), ui.sidebar.clone(), dir);
    } else if self_test {
        crate::selftest::run(ctx.clone(), ui.window.clone(), ui.sidebar.clone());
    }
}

fn pages_of(ctx: &Ctx) -> Vec<Page> {
    ctx.state.borrow().meta.page.clone()
}

fn fill_sidebar(ctx: &Ctx, ui: &Ui) {
    while let Some(row) = ui.sidebar.row_at_index(0) {
        ui.sidebar.remove(&row);
    }
    for page in pages_of(ctx) {
        let row = gtk::Box::builder().spacing(12).margin_top(6).margin_bottom(6).margin_start(6).build();
        row.append(&gtk::Image::from_icon_name(&page.icon));
        row.append(&gtk::Label::builder().label(tr(&page.title)).xalign(0.0).build());
        ui.sidebar.append(&row);
    }
}

/// Strings that do not belong to a page; refreshed when the language changes.
fn relabel(ctx: &Ctx, ui: &Ui) {
    ui.window.set_title(Some(&tr("Umbriel Settings")));
    if let Some(sidebar) = ui.sidebar.ancestor(adw::NavigationPage::static_type()).and_downcast::<adw::NavigationPage>() {
        sidebar.set_title(&tr("Umbriel Settings"));
    }
    ui.search.set_placeholder_text(Some(&tr("Search all settings")));
    ui.save.set_label(&tr("Save"));
    ui.revert.set_label(&tr("Revert"));
    ui.save.set_tooltip_text(Some(&tr("Check the configuration with umbriel and write it")));
    ui.revert.set_tooltip_text(Some(&tr("Discard unsaved changes")));
    let _ = ctx;
}

fn show_page(ctx: &Ctx, ui: &Ui) {
    let pages = pages_of(ctx);
    let Some(page) = pages.get(ui.current.get()) else { return };
    ctx.clear_refreshers();
    let scroll = current_scroll(ui);
    let widget = pages::build(ctx, page);
    ui.content.set_title(&tr(&page.title));
    ui.page_holder.set_child(Some(&widget));
    if let Some(key) = ui.focus.borrow_mut().take() {
        focus_key(widget.upcast_ref(), &key);
    } else if let Some(value) = scroll {
        // Keep the place after edits that add or remove rows.
        glib::idle_add_local_once({
            let widget = widget.clone();
            move || set_scroll(widget.upcast_ref(), value)
        });
    }
}

fn scrolled(widget: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    let mut child = widget.first_child();
    while let Some(w) = child {
        if let Ok(s) = w.clone().downcast::<gtk::ScrolledWindow>() {
            return Some(s);
        }
        if let Some(found) = scrolled(&w) {
            return Some(found);
        }
        child = w.next_sibling();
    }
    None
}

fn current_scroll(ui: &Ui) -> Option<f64> {
    let child = ui.page_holder.child()?;
    scrolled(&child).map(|s| s.vadjustment().value())
}

fn set_scroll(widget: &gtk::Widget, value: f64) {
    if let Some(s) = scrolled(widget) {
        s.vadjustment().set_value(value);
    }
}

/// Rows carry their key path as tooltip; focusing one scrolls it into view.
fn focus_key(widget: &gtk::Widget, key: &str) {
    fn find(widget: &gtk::Widget, key: &str) -> Option<gtk::Widget> {
        if widget.tooltip_text().as_deref() == Some(key) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(w) = child {
            if let Some(found) = find(&w, key) {
                return Some(found);
            }
            child = w.next_sibling();
        }
        None
    }
    let widget = widget.clone();
    let key = key.to_owned();
    glib::idle_add_local_once(move || {
        if let Some(row) = find(&widget, &key) {
            row.grab_focus();
            row.add_css_class("search-hit");
        }
    });
}

fn show_search(ctx: &Ctx, ui: &Rc<Ui>, text: &str) {
    ctx.clear_refreshers();
    let needle = text.to_lowercase();
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder().title(tr("Search results")).build();
    let mut count = 0;
    for (index, p) in pages_of(ctx).iter().enumerate() {
        for g in &p.group {
            for item in &g.items {
                let label = tr(&item.label);
                let haystack = format!("{} {} {} {}", label, item.label, item.path, item.description.as_deref().map(tr).unwrap_or_default()).to_lowercase();
                if !haystack.contains(&needle) {
                    continue;
                }
                count += 1;
                if count > 200 {
                    continue;
                }
                let row = adw::ActionRow::builder()
                    .title(&label)
                    .subtitle(format!("{} › {} · {}", tr(&p.title), tr(&g.title), item.path))
                    .activatable(true)
                    .build();
                row.set_use_markup(false);
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                let (ui2, path, fixed) = (ui.clone(), item.path.clone(), g.kind == GroupKind::Fields);
                row.connect_activated(move |_| {
                    if fixed {
                        *ui2.focus.borrow_mut() = Some(path.clone());
                    }
                    ui2.search.set_text("");
                    if let Some(row) = ui2.sidebar.row_at_index(index as i32) {
                        ui2.sidebar.select_row(Some(&row));
                    }
                });
                group.add(&row);
            }
        }
    }
    if count == 0 {
        page.add(&{
            let g = adw::PreferencesGroup::new();
            g.add(&adw::ActionRow::builder().title(tr("No matching settings")).build());
            g
        });
    } else {
        group.set_description(Some(&trf("{} settings found", &[&count.to_string()])));
        page.add(&group);
    }
    ui.content.set_title(&tr("Search results"));
    ui.page_holder.set_child(Some(&page));
}

fn update_status(ctx: &Ctx, ui: &Ui) {
    let state = ctx.state.borrow();
    let changes = state.session.changes();
    let dirty = !changes.is_empty();
    ui.save.set_sensitive(dirty);
    ui.revert.set_sensitive(dirty);
    let mut messages = Vec::new();
    if dirty {
        let names: Vec<String> = changes.iter().map(|(f, _, _)| display_name(f)).collect();
        messages.push(trf("Unsaved changes in {}", &[&names.join(", ")]));
    }
    if state.backend.is_none() {
        messages.push(tr("umbriel was not found: showing the bundled option list, and saving cannot be checked."));
    } else if !state.schema.live {
        messages.push(tr("Could not read the option list from umbriel; showing the bundled one."));
    }
    let closure = state.session.closure();
    if let Some(w) = closure.warnings.first().or(closure.errors.first()) {
        messages.push(w.clone());
    }
    ui.banner.set_title(&messages.join(" · "));
    ui.banner.set_revealed(!messages.is_empty());
}

fn save_config(ctx: &Ctx, ui: &Rc<Ui>) {
    let staging = {
        let state = ctx.state.borrow();
        commit::stage(&state.session)
    };
    let staging = match staging {
        Ok(s) => s,
        Err(e) => return ctx.toast(&e),
    };
    let validation = {
        let state = ctx.state.borrow();
        state.backend.as_ref().map(|b| commit::validate(b as &dyn Umbriel, &state.session, &staging))
    };
    drop(staging);
    let write = {
        let (ctx, ui) = (ctx.clone(), ui.clone());
        move || {
            let result = commit::write(&mut ctx.state.borrow_mut().session);
            match result {
                Ok(files) => {
                    let names: Vec<String> = files.iter().map(|f| display_name(f)).collect();
                    ctx.toast(&trf("Saved {}", &[&names.join(", ")]));
                }
                Err(e) => ctx.toast(&e),
            }
            update_status(&ctx, &ui);
            ctx.refresh();
        }
    };
    let (heading, body, allow) = match validation {
        Some(Err(e)) => (tr("Could not check the configuration"), e, true),
        Some(Ok(v)) if v.blocks_saving() => {
            let errors = v.new.iter().any(|d| d.is_error());
            let lines: Vec<String> = v
                .new
                .iter()
                .map(|d| {
                    let place = match (&d.file, d.line) {
                        (Some(f), Some(l)) => format!("{}:{l}: ", display_name(std::path::Path::new(f))),
                        _ => String::new(),
                    };
                    format!("{place}{}", d.message)
                })
                .collect();
            let heading = if errors { tr("umbriel rejects these changes") } else { tr("umbriel warns about these changes") };
            (heading, lines.join("\n"), !errors)
        }
        Some(Ok(_)) => return write(),
        None => (tr("Save without checking?"), tr("umbriel was not found, so the configuration cannot be checked before it is written."), true),
    };
    let dialog = adw::AlertDialog::builder().heading(heading).body(body).close_response("cancel").build();
    dialog.add_response("cancel", &tr("Cancel"));
    if allow {
        dialog.add_response("save", &tr("Save Anyway"));
        dialog.set_response_appearance("save", adw::ResponseAppearance::Destructive);
    }
    dialog.connect_response(None, move |_, response| {
        if response == "save" {
            write();
        }
    });
    dialog.present(Some(&ui.window));
}

fn app_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let language = gio::Menu::new();
    language.append(Some(&tr("Follow the System")), Some("app.language::auto"));
    language.append(Some("English"), Some("app.language::en"));
    language.append(Some("简体中文"), Some("app.language::zh_CN"));
    menu.append_submenu(Some(&tr("Language")), &language);
    let file = gio::Menu::new();
    file.append(Some(&tr("Open Configuration File")), Some("app.open-config"));
    file.append(Some(&tr("Reload from Disk")), Some("app.reload"));
    menu.append_section(None, &file);
    menu.append(Some(&tr("About Umbriel Settings")), Some("app.about"));
    menu
}

fn install_actions(app: &adw::Application, ctx: &Ctx, ui: &Rc<Ui>) {
    let current = prefs::load().language.unwrap_or_else(|| "auto".into());
    let language = gio::SimpleAction::new_stateful("language", Some(glib::VariantTy::STRING), &current.to_variant());
    {
        let (ctx, ui) = (ctx.clone(), ui.clone());
        language.connect_activate(move |action, parameter| {
            let Some(code) = parameter.and_then(|p| p.get::<String>()) else { return };
            action.set_state(&code.to_variant());
            i18n::set_language(Language::from_code(&code).unwrap_or_else(i18n::detect));
            prefs::save(&prefs::Prefs { language: Some(code) });
            let menu_button = ui.sidebar.ancestor(adw::ToolbarView::static_type());
            if let Some(toolbar) = menu_button.and_downcast::<adw::ToolbarView>() {
                rebuild_menu(&toolbar);
            }
            fill_sidebar(&ctx, &ui);
            relabel(&ctx, &ui);
            if let Some(row) = ui.sidebar.row_at_index(ui.current.get() as i32) {
                ui.sidebar.select_row(Some(&row));
            }
            show_page(&ctx, &ui);
            update_status(&ctx, &ui);
        });
    }
    app.add_action(&language);

    let open = gio::SimpleAction::new("open-config", None);
    {
        let (ctx, ui) = (ctx.clone(), ui.clone());
        open.connect_activate(move |_, _| {
            let root = ctx.state.borrow().session.root().to_path_buf();
            if !root.exists() {
                ctx.toast(&tr("The configuration file does not exist yet; it is created when you save."));
                return;
            }
            gtk::FileLauncher::new(Some(&gio::File::for_path(root))).launch(Some(&ui.window), gio::Cancellable::NONE, |_| {});
        });
    }
    app.add_action(&open);

    let reload = gio::SimpleAction::new("reload", None);
    {
        let (ctx, ui) = (ctx.clone(), ui.clone());
        reload.connect_activate(move |_, _| {
            let result = ctx.state.borrow_mut().session.revert();
            if let Err(e) = result {
                ctx.toast(&e);
            }
            show_page(&ctx, &ui);
            update_status(&ctx, &ui);
        });
    }
    app.add_action(&reload);

    let about = gio::SimpleAction::new("about", None);
    {
        let (ctx, ui) = (ctx.clone(), ui.clone());
        about.connect_activate(move |_, _| {
            let state = ctx.state.borrow();
            let schema = if state.schema.live { state.schema.version.clone() } else { format!("{} ({})", state.schema.version, tr("bundled")) };
            let dialog = adw::AboutDialog::builder()
                .application_name(tr("Umbriel Settings"))
                .application_icon("preferences-system-symbolic")
                .version(env!("CARGO_PKG_VERSION"))
                .license_type(gtk::License::MitX11)
                .comments(trf("Settings for the umbriel compositor. Option list: umbriel {}. Configuration: {}", &[&schema, &state.session.root().to_string_lossy()]))
                .build();
            dialog.present(Some(&ui.window));
        });
    }
    app.add_action(&about);
}

fn rebuild_menu(toolbar: &adw::ToolbarView) {
    // The menu button lives in the sidebar header; find it and give it a menu in the new language.
    fn find(widget: &gtk::Widget) -> Option<gtk::MenuButton> {
        if let Ok(b) = widget.clone().downcast::<gtk::MenuButton>() {
            return Some(b);
        }
        let mut child = widget.first_child();
        while let Some(w) = child {
            if let Some(found) = find(&w) {
                return Some(found);
            }
            child = w.next_sibling();
        }
        None
    }
    if let Some(button) = find(toolbar.upcast_ref()) {
        button.set_menu_model(Some(&app_menu()));
    }
}
