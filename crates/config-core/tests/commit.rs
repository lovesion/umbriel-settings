use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use toml_edit::Value;
use umbriel_config_core::backend::{ConfigGet, Diagnostic, Umbriel};
use umbriel_config_core::commit::{stage, validate, write};
use umbriel_config_core::provenance::load_closure;
use umbriel_config_core::session::Session;
use umbriel_config_core::KeySegment;

fn write_file(base: &Path, name: &str, text: &str) -> PathBuf {
    let path = base.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path.canonicalize().unwrap()
}

fn path(parts: &[&str]) -> Vec<KeySegment> {
    parts.iter().map(|p| (*p).into()).collect()
}

/// Validates with this crate's own loader: an error per `gap` above 100, a warning per missing include.
struct FakeUmbriel {
    seen: RefCell<Vec<PathBuf>>,
}

impl Umbriel for FakeUmbriel {
    fn schema_json(&self) -> Result<String, String> {
        unimplemented!()
    }
    fn validate(&self, root: &Path) -> Result<Vec<Diagnostic>, String> {
        self.seen.borrow_mut().push(root.to_path_buf());
        let closure = load_closure(root)?;
        let mut out: Vec<Diagnostic> = closure
            .warnings
            .iter()
            .map(|w| Diagnostic { severity: "warning".into(), message: w.clone(), file: None, line: None, column: None })
            .collect();
        if let Some(gap) = closure.values.get("layout.gap").and_then(Value::as_integer).filter(|g| *g > 100) {
            let file = closure.leaves["layout.gap"].file.to_string_lossy().into_owned();
            out.push(Diagnostic { severity: "error".into(), message: format!("gap {gap} out of range"), file: Some(file), line: Some(1), column: Some(1) });
        }
        Ok(out)
    }
    fn outputs(&self) -> Result<serde_json::Value, String> {
        unimplemented!()
    }
    fn config_get(&self, _: &str) -> Result<ConfigGet, String> {
        unimplemented!()
    }
    fn config_set(&self, _: &str, _: &str) -> Result<(), String> {
        unimplemented!()
    }
    fn config_unset(&self, _: &str) -> Result<(), String> {
        unimplemented!()
    }
}

fn fake() -> FakeUmbriel {
    FakeUmbriel { seen: RefCell::new(Vec::new()) }
}

fn tree(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let root = write_file(dir, "config.toml", "include.files = ['conf.d/mid.toml', 'missing.toml']\n[layout]\nmode = 'master'\n");
    let mid = write_file(dir, "conf.d/mid.toml", "include.files = ['leaf.toml']\n[input.cursor]\nsize = 24\n");
    let leaf = write_file(dir, "conf.d/leaf.toml", "[layout]\ngap = 8\n");
    (root, mid, leaf)
}

#[test]
fn staged_closure_merges_exactly_like_the_session_and_is_cleaned_up() {
    let dir = tempdir().unwrap();
    let (root, mid, leaf) = tree(dir.path());
    let mut s = Session::open(&root, "").unwrap();
    s.set(&path(&["layout", "gap"]), Value::from(16)).unwrap();

    let staging = stage(&s).unwrap();
    // The changed leaf and both of its ancestors are staged; nothing else.
    let originals: Vec<_> = staging.files.values().cloned().collect();
    assert_eq!(originals.len(), 3);
    for file in [&root, &mid, &leaf] {
        assert!(originals.contains(file));
    }
    let staged = load_closure(&staging.root).unwrap();
    assert_eq!(staged.values.len(), s.closure().values.len());
    for (key, value) in &s.closure().values {
        // The staged root lists the staged copies instead of the originals.
        if !key.starts_with("include.") {
            assert_eq!(staged.values[key].to_string(), value.to_string(), "{key}");
        }
    }
    assert_eq!(staged.values["layout.gap"].as_integer(), Some(16));
    // The originals are untouched and staged copies vanish with the staging.
    assert!(fs::read_to_string(&leaf).unwrap().contains("gap = 8"));
    let staged_files: Vec<_> = staging.files.keys().cloned().collect();
    drop(staging);
    assert!(staged_files.iter().all(|f| !f.exists()));
}

#[test]
fn validation_reports_only_new_problems_with_original_file_names() {
    let dir = tempdir().unwrap();
    let (root, _, leaf) = tree(dir.path());
    let mut s = Session::open(&root, "").unwrap();
    let backend = fake();

    s.set(&path(&["layout", "gap"]), Value::from(12)).unwrap();
    let staging = stage(&s).unwrap();
    let result = validate(&backend, &s, &staging).unwrap();
    // The missing include is a warning the disk config already has.
    assert_eq!(result.all.len(), 1);
    assert!(!result.blocks_saving());

    s.set(&path(&["layout", "gap"]), Value::from(500)).unwrap();
    let staging = stage(&s).unwrap();
    let result = validate(&backend, &s, &staging).unwrap();
    assert_eq!(result.new.len(), 1);
    assert_eq!(result.new[0].file.as_deref(), Some(&*leaf.to_string_lossy()));
    assert!(result.blocks_saving());
}

#[test]
fn write_replaces_changed_files_keeps_backups_and_detects_external_edits() {
    let dir = tempdir().unwrap();
    let (root, mid, leaf) = tree(dir.path());
    let mut s = Session::open(&root, "").unwrap();
    s.set(&path(&["layout", "gap"]), Value::from(20)).unwrap();
    s.set(&path(&["layout", "mode"]), Value::from("dwindle")).unwrap();

    let written = write(&mut s).unwrap();
    assert_eq!(written, vec![leaf.clone(), root.clone()]);
    assert!(fs::read_to_string(&leaf).unwrap().contains("gap = 20"));
    assert!(fs::read_to_string(leaf.with_file_name("leaf.toml.bak")).unwrap().contains("gap = 8"));
    assert!(!mid.with_file_name("mid.toml.bak").exists());
    assert!(!s.is_dirty());

    s.set(&path(&["layout", "gap"]), Value::from(21)).unwrap();
    fs::write(&leaf, "[layout]\ngap = 99\n").unwrap();
    assert!(write(&mut s).unwrap_err().contains("changed on disk"));
    assert_eq!(fs::read_to_string(&leaf).unwrap(), "[layout]\ngap = 99\n");
}

#[test]
fn a_new_root_is_created_with_its_directory() {
    let dir = tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let default = write_file(&base, "share/default.toml", "[layout]\ngap = 8\n");
    let mut perms = fs::metadata(&default).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&default, perms.clone()).unwrap();
    let root = base.join("home/.config/umbriel/config.toml");
    let initial = umbriel_config_core::backend::initial_user_config(Some(&default));
    let mut s = Session::open(&root, &initial).unwrap();
    s.set(&path(&["layout", "gap"]), Value::from(4)).unwrap();

    let staging = stage(&s).unwrap();
    assert_eq!(load_closure(&staging.root).unwrap().values["layout.gap"].as_integer(), Some(4));
    drop(staging);
    write(&mut s).unwrap();
    let text = fs::read_to_string(&root).unwrap();
    assert!(text.contains("default.toml") && text.contains("gap = 4"), "{text}");

    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&default, perms).unwrap();
}
