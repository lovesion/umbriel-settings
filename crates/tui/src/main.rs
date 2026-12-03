mod app;
mod check;
mod view;

use app::App;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use std::path::PathBuf;
use std::process::ExitCode;
use umbriel_settings_model::i18n::{self, Language};
use umbriel_settings_model::prefs;
use umbriel_settings_model::state::State;

#[derive(Default)]
struct Args {
    config: Option<PathBuf>,
    language: Option<String>,
    dump: Option<PathBuf>,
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
            "--dump" => args.dump = Some(PathBuf::from(value("--dump")?)),
            "--self-test" => args.self_test = true,
            "-h" | "--help" => {
                println!("usage: umbriel-settings-tui [-c CONFIG] [--lang en|zh_CN] [--dump DIR | --self-test]");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let language = args.language.or(prefs::load().language).and_then(|c| Language::from_code(&c)).unwrap_or_else(i18n::detect);
    i18n::set_language(language);
    let state = match State::open(args.config) {
        Ok(state) => state,
        Err(e) => {
            eprintln!("{}: {e}", i18n::tr("Cannot open the configuration"));
            return ExitCode::FAILURE;
        }
    };
    let mut app = App::new(state);
    if let Some(dir) = args.dump {
        return check::dump(&mut app, &dir);
    }
    if args.self_test {
        return check::self_test(app);
    }
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app);
    ratatui::restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    while !app.quit {
        terminal.draw(|frame| view::draw(frame, app))?;
        if let Event::Key(key) = event::read()? {
            if key.kind == KeyEventKind::Press {
                app.handle(key);
            }
        }
    }
    Ok(())
}
