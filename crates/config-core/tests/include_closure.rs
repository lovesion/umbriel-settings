use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;
use toml_edit::{Table, Value};
use umbriel_config_core::edit::{plan_write, set_value, WriteValue};
use umbriel_config_core::provenance::{load_closure, Closure};
use umbriel_config_core::KeySegment::{self, Index};

fn write(base: &Path, name: &str, text: &str) -> PathBuf {
    let path = base.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path.canonicalize().unwrap()
}

fn check_origin(c: &Closure, merged: &str, file: &Path, local: &[KeySegment]) {
    let origin = &c.leaves[merged];
    assert_eq!(origin.file.as_path(), file);
    assert_eq!(origin.key_path_in_file.as_slice(), local);
}

#[test]
fn follows_declarations_tracks_missing_and_maps_merged_indices_back_to_local_indices() {
    let dir = tempdir().unwrap();
    let d = dir.path().canonicalize().unwrap();
    let base = write(&d, "parts/deeper/base.toml", r#"
[layout]
gap = 1
keep = true
[[window_rule]]
id = "b0"
[[window_rule]]
id = "b1"
"#);
    let part = write(&d, "parts/part.toml", r#"
include.files = ["unused/../deeper/base.toml", "missing.toml"]
include.optional.files = ["optional.toml"]
layout.gap = 2
[[window_rule]]
id = "p0"
"#);
    let later = write(&d, "later.toml", r#"
layout.gap = 3
order = "required"
[[window_rule]]
id = "l0"
"#);
    let opt = write(&d, "opt.toml", r#"
order = "optional"
window_rule = [{ id = "o0" }, {}]
"#);
    let root = write(&d, "root.toml", r#"
include.files = ["parts/part.toml", "later.toml", "parts/./deeper/base.toml"]
include.optional.files = ["opt.toml"]
layout.gap = 4
[[window_rule]]
id = "r0"
"#);
    let mut c = load_closure(&root).unwrap();
    assert_eq!(c.files, vec![root.clone(), part.clone(), base.clone(), d.join("parts/missing.toml"),
        d.join("parts/optional.toml"), later.clone(), opt.clone()]);
    assert_eq!(c.warnings.len(), 2);
    assert!(c.warnings[0].contains("include not found") && c.warnings[0].contains("missing.toml"));
    assert!(c.warnings[1].contains("duplicate skipped") && c.warnings[1].contains("base.toml"));
    // Only the root's own include lists are reported, as settings of the root.
    let includes: Vec<_> = c.leaves.iter().filter(|(k, _)| k.starts_with("include.")).collect();
    assert!(!includes.is_empty() && includes.iter().all(|(_, o)| o.file == root));
    check_origin(&c, "layout.gap", &root, &["layout".into(), "gap".into()]);
    check_origin(&c, "layout.keep", &base, &["layout".into(), "keep".into()]);
    check_origin(&c, "order", &opt, &["order".into()]);
    for (global, file, local) in [(0, &base, 0), (1, &base, 1), (2, &part, 0),
                                  (3, &later, 0), (4, &opt, 0), (6, &root, 0)] {
        check_origin(&c, &format!("window_rule[{global}].id"), file,
            &["window_rule".into(), Index(local), "id".into()]);
    }
    let empty = &c.entries["window_rule[5]"];
    assert_eq!(empty.file, opt);
    assert_eq!(empty.key_path_in_file, vec!["window_rule".into(), Index(1)]);
    let merged = ["window_rule".into(), Index(4), "id".into()];
    let target = plan_write(&c, &merged, Value::from("updated")).unwrap();
    assert_eq!(target.file, opt);
    let WriteValue::Set(value) = target.value else { panic!("expected Set") };
    let doc = &mut c.documents.get_mut(&target.file).unwrap().doc;
    set_value(doc, &target.key_path_in_file, value).unwrap();
    assert_eq!(doc["window_rule"][0]["id"].as_str(), Some("updated"));
    assert!(fs::read_to_string(&opt).unwrap().contains("o0"));

    let absent = plan_write(&c, &["layout".into(), "mode".into()], Value::from("master")).unwrap();
    assert_eq!(absent.file, root);
    let inherited = plan_write(&c, &["window_rule".into(), Index(3), "new".into()], Value::from(true)).unwrap();
    assert_eq!(inherited.file, later);
    assert_eq!(inherited.key_path_in_file, vec!["window_rule".into(), Index(0), "new".into()]);
    let owned = plan_write(&c, &["window_rule".into(), Index(6), "new".into()], Value::from(true)).unwrap();
    assert_eq!(owned.file, root);
    assert_eq!(owned.key_path_in_file, vec!["window_rule".into(), Index(0), "new".into()]);
    assert!(plan_write(&c, &["window_rule".into(), Index(7), "new".into()], Value::from(true)).is_err());
    let append = plan_write(&c, &["window_rule".into()], Table::new()).unwrap();
    assert_eq!(append.file, root);
    assert!(matches!(append.value, WriteValue::Append(_)));
}

#[test]
fn empty_array_and_shape_changes_remove_stale_origins() {
    let dir = tempdir().unwrap();
    let d = dir.path();
    let old = write(d, "old.toml", r#"
window_rule = [{ id = "one" }]
point = [3, 4]
x = { y = true }
mixed = [{ id = "two" }]
was_scalar = false
"#);
    let root = write(d, "root.toml", r#"
include.files = ["old.toml"]
window_rule = []
point = [5, 6]
x = 42
mixed = [{ z = 2 }, 4]
was_scalar = { now = "table" }
"#);
    let c = load_closure(&root).unwrap();
    for key in ["window_rule", "point", "x", "mixed"] {
        check_origin(&c, key, &root, &[key.into()]);
    }
    assert_eq!(c.leaves.len(), 6, "the five keys and the root's include.files");
    assert!(c.entries.is_empty());
    assert!(!c.leaves.values().any(|o| o.file == old));
    check_origin(&c, "was_scalar.now", &root, &["was_scalar".into(), "now".into()]);
}

#[test]
fn appending_after_an_included_empty_array_targets_the_root() {
    let dir = tempdir().unwrap();
    let base = write(dir.path(), "base.toml", "window_rule = []\n");
    let root = write(dir.path(), "root.toml", "include.files = ['base.toml']\n");
    let c = load_closure(&root).unwrap();
    let path = ["window_rule".into()];
    assert_eq!(c.leaves["window_rule"].file, base);
    assert_eq!(plan_write(&c, &path, Table::new()).unwrap().file, root);
}

#[test]
fn merge_complete_subtrees_and_break_cycles() {
    let dir = tempdir().unwrap();
    let d = dir.path();
    let first = write(d, "first.toml", "rules = [{ id = 1 }]\n");
    write(d, "reset.toml", "rules = []\ninclude.files = ['root.toml']\n");
    let second = write(d, "second.toml", "include.files = ['reset.toml']\nrules = [{ id = 2 }]\n");
    let root = write(d, "root.toml", "include.files = ['first.toml', 'second.toml']\n");
    let c = load_closure(&root).unwrap();
    check_origin(&c, "rules[0].id", &first, &["rules".into(), Index(0), "id".into()]);
    check_origin(&c, "rules[1].id", &second, &["rules".into(), Index(0), "id".into()]);
    assert_eq!(c.warnings.len(), 1);
    assert!(c.warnings[0].contains("cycle or duplicate"));
}

#[test]
fn env_expands_before_tilde_in_a_child_process_with_its_own_home() {
    let dir = tempdir().unwrap();
    let d = dir.path();
    for key in ["home", "braces", "tilde", "combined"] {
        write(d, &format!("home/{key}.toml"), &format!("{key} = true\n"));
    }
    let root = write(d, "root.toml", r#"
include.files = ["$HOME/home.toml", "${PROTO_DIR}/braces.toml", "~/tilde.toml", "$PROTO_TILDE/${PROTO_UNDEFINED}combined.toml"]
"#);
    let output = Command::new(env!("CARGO_BIN_EXE_proto-check"))
        .arg("closure").arg(root)
        .env("HOME", d.join("home")).env("PROTO_DIR", d.join("home"))
        .env("PROTO_TILDE", "~").env_remove("PROTO_UNDEFINED").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(report.contains("warnings (0):"), "{report}");
    for key in ["home", "braces", "tilde", "combined"] {
        assert!(report.lines().any(|line| line.starts_with(&format!("{key}\t"))), "{report}");
    }
}

#[test]
fn coverage_keeps_quoted_keys_distinct_and_lists_unknown_leaves() {
    let dir = tempdir().unwrap();
    let root = write(dir.path(), "root.toml", r#"
global_shortcuts."org.example.App"."push.to.talk" = "Mod+Q"
unknown."a.b" = 1
unknown.a.b = 2
[[window_rule]]
match.app_id = "example"
"#);
    let schema = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/schema-sample.json");
    let output = Command::new(env!("CARGO_BIN_EXE_proto-check")).arg("coverage")
        .arg(schema).arg(&root).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(report.contains("global_shortcuts.\"org.example.App\".\"push.to.talk\"\tglobal_shortcuts.<name>.<name>"));
    assert!(report.contains("window_rule[0].match.app_id\twindow_rule[].match.app_id"));
    assert!(report.contains("unmatched (2):"));
    let c = load_closure(&root).unwrap();
    assert!(c.leaves.contains_key("unknown.\"a.b\"") && c.leaves.contains_key("unknown.a.b"));
}

#[test]
fn rejects_malformed_include_and_existing_non_file_even_if_optional() {
    let dir = tempdir().unwrap();
    for input in ["include = 2", "include = { unknown = [] }", "include.files = [1]",
        "include.optional.files = 'x'", "include.optional.files = ['.']"] {
        let root = write(dir.path(), "bad.toml", input);
        assert!(load_closure(&root).is_err(), "{input}");
    }
}

#[cfg(unix)]
#[test]
fn symlink_uses_declaring_directory_and_canonical_identity() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let d = dir.path();
    let real = write(d, "real/part.toml", "include.files = ['local.toml']\n");
    let local = write(d, "alias/local.toml", "here = 1\n");
    symlink(real, d.join("alias/part.toml")).unwrap();
    let root = write(d, "root.toml", "include.files = ['alias/part.toml', 'real/part.toml']\n");
    let c = load_closure(&root).unwrap();
    check_origin(&c, "here", &local, &["here".into()]);
    assert_eq!(c.warnings.len(), 1);
    assert!(c.warnings[0].contains("duplicate skipped"));
}

#[test]
fn same_name_preset_hides_pool_and_duplicate_declarations_are_reported() {
    let dir = tempdir().unwrap();
    write(dir.path(), "base.toml", "effects.pool.fx.choose = ['a']\n");
    let root = write(dir.path(), "root.toml", "include.files = ['base.toml']\neffects.preset.fx.kind = 'screen'\n");
    let c = load_closure(&root).unwrap();
    assert_eq!(c.warnings.len(), 1);
    assert!(!c.leaves.contains_key("effects.pool.fx.choose"));
    assert!(c.leaves.contains_key("effects.preset.fx.kind"));
    let root = write(dir.path(), "root.toml", "include.files = ['base.toml']\neffects.pool.fx.kind = 'screen'\n");
    let c = load_closure(&root).unwrap();
    assert_eq!(c.errors.len(), 1);
    assert!(c.errors[0].contains("effects.pool.fx"));
    assert!(c.leaves.contains_key("effects.pool.fx.choose"));
    assert!(c.leaves.contains_key("effects.pool.fx.kind"));
}
