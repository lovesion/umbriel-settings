//! Talks to umbriel through its command-line interface (`umbriel config …`, `umbriel outputs`).
//! The CLI forwards runtime commands to the compositor's IPC socket, so this works the same
//! for offline commands (schema, validate) and live ones (config set/get/unset, outputs).

use serde::Deserialize;
use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: String,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl Diagnostic {
    pub fn is_error(&self) -> bool {
        self.severity == "error"
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct ConfigGet {
    pub value: serde_json::Value,
    #[serde(rename = "override")]
    pub overridden: bool,
}

pub trait Umbriel {
    fn schema_json(&self) -> Result<String, String>;
    /// `umbriel config validate -c root --json`. Every warning makes a config invalid.
    fn validate(&self, root: &Path) -> Result<Vec<Diagnostic>, String>;
    /// `umbriel outputs --json`; fails when no compositor is reachable.
    fn outputs(&self) -> Result<serde_json::Value, String>;
    fn config_get(&self, key: &str) -> Result<ConfigGet, String>;
    /// `value` is a TOML literal, e.g. `12`, `"master"` or `[0.5, 1.0]`.
    fn config_set(&self, key: &str, value: &str) -> Result<(), String>;
    fn config_unset(&self, key: &str) -> Result<(), String>;
}

pub struct Cli {
    program: PathBuf,
}

impl Cli {
    pub fn new(program: PathBuf) -> Self {
        Cli { program }
    }

    /// Finds `umbriel` on `PATH`.
    pub fn find() -> Option<Self> {
        let name = if cfg!(windows) { "umbriel.exe" } else { "umbriel" };
        env::split_paths(&env::var_os("PATH")?)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
            .map(Cli::new)
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    fn run<I, S>(&self, args: I) -> Result<(bool, String, String), String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = Command::new(&self.program)
            .args(args)
            .output()
            .map_err(|e| format!("{}: {e}", self.program.display()))?;
        Ok((
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }

    fn checked<I, S>(&self, args: I) -> Result<String, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        match self.run(args)? {
            (true, stdout, _) => Ok(stdout),
            (false, stdout, stderr) => Err(failure(&stdout, &stderr)),
        }
    }
}

fn failure(stdout: &str, stderr: &str) -> String {
    let text = if stderr.trim().is_empty() { stdout } else { stderr };
    text.trim().to_owned()
}

impl Umbriel for Cli {
    fn schema_json(&self) -> Result<String, String> {
        self.checked(["config", "schema", "--json"])
    }

    fn validate(&self, root: &Path) -> Result<Vec<Diagnostic>, String> {
        #[derive(Deserialize)]
        struct Report {
            diagnostics: Vec<Diagnostic>,
        }
        // Exits non-zero whenever there are diagnostics; the JSON report is still printed.
        let (_, stdout, stderr) =
            self.run([OsStr::new("config"), OsStr::new("validate"), OsStr::new("-c"), root.as_os_str(), OsStr::new("--json")])?;
        serde_json::from_str::<Report>(&stdout).map(|r| r.diagnostics).map_err(|_| failure(&stdout, &stderr))
    }

    fn outputs(&self) -> Result<serde_json::Value, String> {
        let stdout = self.checked(["outputs", "--json"])?;
        serde_json::from_str(&stdout).map_err(|e| e.to_string())
    }

    fn config_get(&self, key: &str) -> Result<ConfigGet, String> {
        let stdout = self.checked(["config", "get", key, "--json"])?;
        serde_json::from_str(&stdout).map_err(|e| e.to_string())
    }

    fn config_set(&self, key: &str, value: &str) -> Result<(), String> {
        self.checked(["config", "set", key, value]).map(drop)
    }

    fn config_unset(&self, key: &str) -> Result<(), String> {
        self.checked(["config", "unset", key]).map(drop)
    }
}

/// Where umbriel looks for its config when started without `-c` (store.cpp:24-104).
#[derive(Clone, Debug)]
pub struct ConfigRoots {
    /// The user's own file: what the settings app edits.
    pub user: PathBuf,
    /// The first existing candidate, i.e. the config umbriel currently loads.
    pub active: Option<PathBuf>,
}

pub fn config_roots(umbriel_program: Option<&Path>) -> ConfigRoots {
    let user = match (env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()), env::var_os("HOME").filter(|v| !v.is_empty())) {
        (Some(dir), _) => PathBuf::from(dir).join("umbriel/config.toml"),
        (None, Some(home)) => PathBuf::from(home).join(".config/umbriel/config.toml"),
        (None, None) => PathBuf::from(".config/umbriel/config.toml"),
    };
    let mut candidates = vec![user.clone()];
    let dirs = env::var("XDG_CONFIG_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    candidates.extend(dirs.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join("umbriel/config.toml")));
    // The packaged default lives in <prefix>/share; the prefix is where the binary was installed.
    if let Some(prefix) = umbriel_program.and_then(Path::parent).and_then(Path::parent) {
        candidates.push(prefix.join("share/umbriel/config.toml"));
    }
    candidates.push(PathBuf::from("/usr/share/umbriel/config.toml"));
    let active = candidates.into_iter().find(|c| c.exists());
    ConfigRoots { user, active }
}

/// Text for a user config that does not exist yet: it keeps everything the active config does.
pub fn initial_user_config(active: Option<&Path>) -> String {
    match active {
        Some(path) => {
            let mut doc = toml_edit::DocumentMut::new();
            let mut files = toml_edit::Array::new();
            files.push(path.to_string_lossy().into_owned());
            let mut include = toml_edit::Table::new();
            include.insert("files", toml_edit::value(files));
            doc.insert("include", toml_edit::Item::Table(include));
            doc.to_string()
        }
        None => String::new(),
    }
}
