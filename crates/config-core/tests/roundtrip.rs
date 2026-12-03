use umbriel_config_core::document::SourceDocument;

#[test]
fn upstream_example_is_byte_identical() {
    let bytes = include_bytes!("fixtures/example-config.toml");
    let doc = SourceDocument::parse(std::str::from_utf8(bytes).unwrap()).unwrap();
    assert_eq!(doc.render().as_bytes(), &bytes[..]);
}

#[test]
fn preserves_final_newline_convention() {
    for text in ["", "a = 1", "a = 1\n", "# one\na = 1\n"] {
        assert_eq!(SourceDocument::parse(text).unwrap().render(), text);
    }
}
