mod app;
mod keybinds;
mod lists;
mod optional;
mod pages;
mod rows;
mod selftest;
mod shot;
mod window;

use adw::prelude::*;
use app::{Context, State};
use gtk::{gdk, gio, glib};
use std::path::PathBuf;
use umbriel_settings_model::{i18n, meta, prefs};

const APP_ID: &str = "io.github.umbrielsettings.UmbrielSettings";

const CSS: &str = "
.search-hit { background-color: alpha(@accent_bg_color, 0.18); }
";

#[derive(Clone, Default)]
struct Args {
    config: Option<PathBuf>,
    language: Option<String>,
    screenshot: Option<PathBuf>,
    self_test: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "-c" | "--config" => args.config = Some(PathBuf::from(value("--config")?)),
            "--lang" => args.language = Some(value("--lang")?),
            "--screenshot" => args.screenshot = Some(PathBuf::from(value("--screenshot")?)),
            "--self-test" => args.self_test = true,
            "-h" | "--help" => {
                println!("usage: umbriel-settings [-c CONFIG] [--lang en|zh_CN] [--screenshot DIR | --self-test]");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(args)
}

fn main() -> glib::ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(e) => {
            eprintln!("{e}");
            return glib::ExitCode::FAILURE;
        }
    };
    let language = args.language.clone().or(prefs::load().language).and_then(|c| i18n::Language::from_code(&c)).unwrap_or_else(i18n::detect);
    i18n::set_language(language);
    // Han characters shared by Chinese and Japanese take the glyph forms of the preferred
    // language; under an English locale fontconfig may otherwise pick Japanese forms.
    if language == i18n::Language::SimplifiedChinese && std::env::var_os("PANGO_LANGUAGE").is_none() {
        std::env::set_var("PANGO_LANGUAGE", "zh-cn");
    }

    let mut flags = gio::ApplicationFlags::empty();
    if args.screenshot.is_some() || args.self_test {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = adw::Application::builder().application_id(APP_ID).flags(flags).build();
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
    });
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let toasts = adw::ToastOverlay::new();
        match State::open(args.config.clone()) {
            Ok(state) => {
                let ctx = Context::new(state, toasts.clone());
                window::build(app, &ctx, &toasts, args.screenshot.clone(), args.self_test);
            }
            Err(e) => {
                let window = adw::ApplicationWindow::builder().application(app).default_width(560).default_height(320).build();
                let status = adw::StatusPage::builder()
                    .icon_name("dialog-error-symbolic")
                    .title(i18n::tr("Cannot open the configuration"))
                    .description(glib::markup_escape_text(&e).as_str())
                    .build();
                let toolbar = adw::ToolbarView::new();
                toolbar.add_top_bar(&adw::HeaderBar::new());
                toolbar.set_content(Some(&status));
                window.set_content(Some(&toolbar));
                window.present();
            }
        }
    });
    let argv0 = std::env::args().next().unwrap_or_default();
    app.run_with_args(&[argv0])
}
