use serde_json::json;
use umbriel_config_core::schema::{PathTemplate, Schema};
use umbriel_config_core::KeySegment::{self, Index};

#[test]
fn decodes_registry_shapes_and_typed_defaults() {
    let schema = Schema::parse(include_str!("fixtures/schema-sample.json")).unwrap();
    assert_eq!(schema.version, "0.1.0");
    assert_eq!(schema.revision, None);
    assert_eq!(schema.options.len(), 15);
    for opt in &schema.options {
        PathTemplate::parse(&opt.path).unwrap();
    }
    let option = |path: &str| schema.options.iter().find(|e| e.path == path).unwrap();
    let gap = option("layout.gap");
    assert_eq!(gap.kind, "int");
    assert_eq!((gap.min, gap.max), (Some(0.0), Some(500.0)));
    assert_eq!(gap.default, Some(json!(8)));
    assert_eq!(option("keybinds.<name>.repeat").default, Some(json!(true)));
    assert_eq!(option("output.<name>.position").default, None);
    let profile = option("output.<name>.color_profile");
    assert_eq!(profile.values.as_ref().unwrap(), &vec!["none".to_owned(), "edid".to_owned()]);
    assert_eq!(profile.format.as_deref(), Some("path"));
    assert_eq!(profile.default, Some(json!("none")));
    assert_eq!(option("environment").kind, "table");
}

#[test]
fn ignores_extra_metadata_and_keeps_false_zero_and_arrays() {
    let schema = Schema::parse(r#"{"version":"x","revision":"build-1","future":[],
        "options":[{"path":"a","type":"bool","default":false,"help":"x"},
                   {"path":"b","type":"int","default":0},
                   {"path":"c","type":"float_array","default":[]}]}"#).unwrap();
    assert_eq!(schema.revision.as_deref(), Some("build-1"));
    for (entry, default) in schema.options.iter().zip([json!(false), json!(0), json!([])]) {
        assert_eq!(entry.default.as_ref(), Some(&default));
    }
}

fn matches(template: &str, path: &[KeySegment]) -> bool {
    PathTemplate::parse(template).unwrap().matches(path)
}

#[test]
fn matches_whole_key_segments_and_typed_array_indices() {
    assert!(matches("layout.gap", &["layout".into(), "gap".into()]));
    assert!(matches("output.<name>.scale", &["output".into(), "eDP-1".into(), "scale".into()]));
    assert!(matches("global_shortcuts.<name>.<name>",
        &["global_shortcuts".into(), "org.example.App".into(), "push.to.talk".into()]));
    assert!(matches("keybinds.<name>", &["keybinds".into(), "submap[resize],Mod+H".into()]));
    assert!(matches("window_rule[].match.app_id",
        &["window_rule".into(), Index(12), "match".into(), "app_id".into()]));
    assert!(!matches("window_rule[].match.app_id",
        &["window_rule".into(), "12".into(), "match".into(), "app_id".into()]));
    assert!(!matches("keybinds.<name>", &["keybinds".into(), Index(0)]));
    assert!(!matches("layout", &["layout".into(), "gap".into()]));
    assert!(!matches("output.<name>.scale", &["output".into(), "scale".into()]));
    assert!(!matches("layout.gap", &["layout".into(), "gaps".into()]));
}

#[test]
fn rejects_broken_templates() {
    for path in ["", ".a", "a.", "a..b", "a.[].b", "a[0]", "a[][]", "a.<other>", "a.<>"] {
        assert!(PathTemplate::parse(path).is_err(), "{path}");
    }
}
