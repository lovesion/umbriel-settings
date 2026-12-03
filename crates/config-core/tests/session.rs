use std::fs;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use toml_edit::{Table, Value};
use umbriel_config_core::session::{FileChange, Session};
use umbriel_config_core::KeySegment::{self, Index};

fn write(base: &Path, name: &str, text: &str) -> PathBuf {
    let path = base.join(name);
    fs::write(&path, text).unwrap();
    path.canonicalize().unwrap()
}

fn path(parts: &[&str]) -> Vec<KeySegment> {
    parts.iter().map(|p| (*p).into()).collect()
}

fn changed(session: &Session) -> Vec<PathBuf> {
    session.changes().into_iter().map(|(file, _, _)| file).collect()
}

const ROOT: &str = "include.files = ['part.toml']\n\n[layout]\ngap = 4 # mine\n";
const PART: &str = "[layout]\nmode = 'master'\n\n[[window_rule]]\nid = 'p0'\n\n[[window_rule]]\nid = 'p1'\n";

#[test]
fn set_edits_the_declaring_file_and_updates_merged_values() {
    let dir = tempdir().unwrap();
    let root = write(dir.path(), "config.toml", ROOT);
    let part = write(dir.path(), "part.toml", PART);
    let mut s = Session::open(&root, "").unwrap();

    s.set(&path(&["layout", "gap"]), Value::from(10)).unwrap();
    s.set(&path(&["layout", "mode"]), Value::from("dwindle")).unwrap();
    s.set(&["window_rule".into(), Index(1), "id".into()], Value::from("renamed")).unwrap();
    s.set(&path(&["input", "cursor", "size"]), Value::from(32)).unwrap();

    assert_eq!(s.value(&path(&["layout", "gap"])).unwrap().as_integer(), Some(10));
    assert_eq!(s.value(&path(&["layout", "mode"])).unwrap().as_str(), Some("dwindle"));
    assert!(s.text(&root).unwrap().contains("gap = 10 # mine"));
    let text = s.text(&root).unwrap();
    assert!(text.contains("[input.cursor]\nsize = 32"), "{text}");
    assert!(s.text(&part).unwrap().contains("mode = \"dwindle\""));
    assert!(s.text(&part).unwrap().contains("id = \"renamed\""));
    assert_eq!(changed(&s), vec![root.clone(), part.clone()]);
    // Nothing reaches disk before a commit.
    assert_eq!(fs::read_to_string(&part).unwrap(), PART);
}

#[test]
fn read_only_include_values_are_overridden_from_the_root() {
    let dir = tempdir().unwrap();
    let root = write(dir.path(), "config.toml", ROOT);
    let part = write(dir.path(), "part.toml", PART);
    let mut perms = fs::metadata(&part).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&part, perms).unwrap();

    let mut s = Session::open(&root, "").unwrap();
    s.set(&path(&["layout", "mode"]), Value::from("stacking")).unwrap();
    assert_eq!(changed(&s), vec![root.clone()]);
    assert!(s.text(&root).unwrap().contains("mode = \"stacking\""));
    assert_eq!(s.closure().leaves["layout.mode"].file, root);
    // A rule entry cannot be addressed from another file.
    assert!(s.set(&["window_rule".into(), Index(0), "id".into()], Value::from("x")).is_err());
    // Removing only touches writable files.
    assert!(s.remove(&["window_rule".into(), Index(0)]).is_err());

    let mut perms = fs::metadata(&part).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&part, perms).unwrap();
}

#[test]
fn remove_reveals_shadowed_values_and_prunes_empty_tables() {
    let dir = tempdir().unwrap();
    let root = write(dir.path(), "config.toml", "include.files = ['base.toml']\n\n[layout]\ngap = 4\n\n[output.DP-1]\nscale = 1.5\n");
    write(dir.path(), "base.toml", "[layout]\ngap = 12\n");
    let mut s = Session::open(&root, "").unwrap();

    s.remove(&path(&["layout", "gap"])).unwrap();
    assert_eq!(s.value(&path(&["layout", "gap"])).unwrap().as_integer(), Some(12));
    s.remove(&path(&["output", "DP-1", "scale"])).unwrap();
    let text = s.text(&root).unwrap();
    assert!(!text.contains("[layout]"), "{text}");
    assert!(!text.contains("[output"), "{text}");
    assert!(s.remove(&path(&["output", "DP-1"])).is_err());
}

#[test]
fn rule_entries_append_to_root_and_remove_from_their_own_file() {
    let dir = tempdir().unwrap();
    let root = write(dir.path(), "config.toml", ROOT);
    let part = write(dir.path(), "part.toml", PART);
    let mut s = Session::open(&root, "").unwrap();

    let mut rule = Table::new();
    rule.insert("id", toml_edit::value("r0"));
    s.append(&path(&["window_rule"]), rule).unwrap();
    assert_eq!(s.value(&["window_rule".into(), Index(2), "id".into()]).unwrap().as_str(), Some("r0"));

    s.remove(&["window_rule".into(), Index(0)]).unwrap();
    assert!(!s.text(&part).unwrap().contains("p0"));
    let ids: Vec<_> = (0..2)
        .map(|i| s.value(&["window_rule".into(), Index(i), "id".into()]).unwrap().as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["p1", "r0"]);

    s.remove(&path(&["window_rule"])).unwrap();
    assert!(s.closure().entries.is_empty());
}

#[test]
fn missing_root_starts_from_initial_text_and_revert_restores_it() {
    let dir = tempdir().unwrap();
    // Stands in for the packaged default, which users cannot write.
    let default = write(dir.path(), "default.toml", "[layout]\ngap = 8\n");
    let mut perms = fs::metadata(&default).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&default, perms).unwrap();
    let root = dir.path().canonicalize().unwrap().join("config.toml");
    let initial = "[include]\nfiles = [\"default.toml\"]\n";
    let mut s = Session::open(&root, initial).unwrap();

    assert_eq!(s.value(&path(&["layout", "gap"])).unwrap().as_integer(), Some(8));
    assert_eq!(s.changes().len(), 1);
    assert_eq!(s.changes()[0].1, FileChange::Created);

    s.set(&path(&["layout", "gap"]), Value::from(3)).unwrap();
    assert!(s.text(&root).unwrap().contains("gap = 3"));
    s.revert().unwrap();
    assert_eq!(s.text(&root).unwrap(), initial);
    assert!(!root.exists());

    let mut perms = fs::metadata(&default).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&default, perms).unwrap();
}

#[test]
fn failed_edits_leave_the_session_unchanged() {
    let dir = tempdir().unwrap();
    let root = write(dir.path(), "config.toml", ROOT);
    write(dir.path(), "part.toml", PART);
    let mut s = Session::open(&root, "").unwrap();
    assert!(s.set(&["window_rule".into(), Index(9), "id".into()], Value::from("x")).is_err());
    assert!(s.remove(&path(&["nothing", "here"])).is_err());
    assert!(!s.is_dirty());
}
