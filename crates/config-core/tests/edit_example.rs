use toml_edit::{Table, Value};
use umbriel_config_core::document::SourceDocument;
use umbriel_config_core::edit::{append_table_array_entry, remove_value, set_keybind, set_value};
use umbriel_config_core::KeySegment::Index;

const EXAMPLE: &str = include_str!("fixtures/example-config.toml");

// Exactly one contiguous hunk. Check unchanged lines with their original terminators.
fn assert_change(before: &str, after: &str, removed: &[&str], added: &[&str]) {
    let old: Vec<_> = before.split_inclusive('\n').collect();
    let new: Vec<_> = after.split_inclusive('\n').collect();
    let comments = |text: &str| -> Vec<String> {
        text.split_inclusive('\n').filter(|s| s.trim_start().starts_with('#')).map(str::to_owned).collect()
    };
    assert_eq!(comments(before), comments(after));
    assert_eq!(old.len() + added.len(), new.len() + removed.len());
    let hunk = |lines: &[&str], want: &[&str]| {
        lines.iter().map(|line| line.trim_end_matches(&['\r', '\n'][..])).eq(want.iter().copied())
    };
    assert!((0..=old.len() - removed.len()).any(|i| {
        old[..i] == new[..i]
            && hunk(&old[i..i + removed.len()], removed)
            && hunk(&new[i..i + added.len()], added)
            && old[i + removed.len()..] == new[i + added.len()..]
    }), "expected a single hunk replacing {removed:?} with {added:?}");
}

fn parsed(text: &str) -> toml::Value { toml::from_str(text).unwrap() }

#[test]
fn change_existing_nested_scalar() {
    let mut doc = SourceDocument::parse(EXAMPLE).unwrap();
    set_value(&mut doc.doc, &["appearance".into(), "blur".into(), "radius".into()], Value::from(7)).unwrap();
    let text = doc.render();
    assert_change(EXAMPLE, &text, &["radius = 3"], &["radius = 7"]);
    assert_eq!(parsed(&text)["appearance"]["blur"]["radius"].as_integer(), Some(7));
}

#[test]
fn append_window_rule() {
    let mut doc = SourceDocument::parse(EXAMPLE).unwrap();
    let mut rule = Table::new();
    rule.insert("confine_pointer", toml_edit::value(true));
    append_table_array_entry(&mut doc.doc, "window_rule", rule).unwrap();
    let text = doc.render();
    assert_change(EXAMPLE, &text, &[], &["", "[[window_rule]]", "confine_pointer = true"]);
    let result = parsed(&text);
    let rules = result["window_rule"].as_array().unwrap();
    assert_eq!(rules.len(), parsed(EXAMPLE)["window_rule"].as_array().unwrap().len() + 1);
    assert_eq!(rules.last().unwrap()["confine_pointer"].as_bool(), Some(true));
}

#[test]
fn keybind_is_one_quoted_key_and_edits_keep_table_options() {
    let mut doc = SourceDocument::parse(EXAMPLE).unwrap();
    let chord = "submap[resize],Mod+H";
    set_keybind(&mut doc.doc, chord, "window-focus-left").unwrap();
    let first = doc.render();
    let left = r#""submap[resize],Mod+H" = "window-focus-left""#;
    let right = r#""submap[resize],Mod+H" = "window-focus-right""#;
    assert_change(EXAMPLE, &first, &[], &[left]);
    set_keybind(&mut doc.doc, chord, "window-focus-right").unwrap();
    let second = doc.render();
    assert_change(&first, &second, &[left], &[right]);
    assert_eq!(parsed(&second)["keybinds"][chord].as_str(), Some("window-focus-right"));

    set_keybind(&mut doc.doc, "Mod+Return", "spawn foot").unwrap();
    let third = doc.render();
    assert_change(&second, &third,
        &[r#""Mod+Return" = { action = "spawn kitty", repeat = false }"#],
        &[r#""Mod+Return" = { action = "spawn foot", repeat = false }"#]);
    assert_eq!(parsed(&third)["keybinds"]["Mod+Return"]["repeat"].as_bool(), Some(false));
}

#[test]
fn create_deep_key_with_a_single_standard_header() {
    let mut doc = SourceDocument::parse(EXAMPLE).unwrap();
    let path = ["output".into(), "DP-9".into(), "layout".into(), "scrolling".into(),
        "default_extent_fraction".into()];
    set_value(&mut doc.doc, &path, Value::from(0.75)).unwrap();
    let text = doc.render();
    assert_change(EXAMPLE, &text, &[], &["", "[output.DP-9.layout.scrolling]", "default_extent_fraction = 0.75"]);
    assert_eq!(parsed(&text)["output"]["DP-9"]["layout"]["scrolling"]["default_extent_fraction"].as_float(), Some(0.75));
}

#[test]
fn preserve_decor_dotted_and_inline_style() {
    let mut doc = SourceDocument::parse("# lead\na.b.x  =  1  # units\ninline = { old = 1 }\n# tail\n").unwrap();
    set_value(&mut doc.doc, &["a".into(), "b".into(), "x".into()], Value::from(9)).unwrap();
    assert_eq!(doc.render(), "# lead\na.b.x  =  9  # units\ninline = { old = 1 }\n# tail\n");
    set_value(&mut doc.doc, &["a".into(), "c".into(), "y".into()], Value::from(2)).unwrap();
    set_value(&mut doc.doc, &["inline".into(), "child".into(), "flag".into()], Value::from(true)).unwrap();
    let text = doc.render();
    assert!(text.lines().any(|s| s == "a.c.y = 2"));
    assert!(text.lines().any(|s| s.starts_with("inline = {") && s.contains("child = {")));
    assert_eq!(parsed(&text)["inline"]["child"]["flag"].as_bool(), Some(true));
}

#[test]
fn remove_by_local_index_and_reject_bad_edits_without_partial_changes() {
    let mut doc = SourceDocument::parse("[[rule]]\nv = 1\n[[rule]]\nv = 2\n").unwrap();
    let before = doc.render();
    assert!(set_value(&mut doc.doc, &["new".into(), Index(1), "x".into()], Value::from(3)).is_err());
    assert!(remove_value(&mut doc.doc, &["rule".into(), Index(7)]).is_err());
    assert_eq!(doc.render(), before);
    remove_value(&mut doc.doc, &["rule".into(), Index(0), "v".into()]).unwrap();
    remove_value(&mut doc.doc, &["rule".into(), Index(0)]).unwrap();
    assert_eq!(parsed(&doc.render())["rule"][0]["v"].as_integer(), Some(2));
}
