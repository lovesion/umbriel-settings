//! Translations from gettext `.po` files bundled into the binary.
//!
//! English is the source language. The catalogs are parsed here rather than through libintl so
//! the language can be switched at runtime and behaves the same on every platform.

use std::collections::HashMap;
use std::env;
use std::sync::RwLock;

const ZH_CN: &[&str] = &[include_str!("../../../po/zh_CN.po"), include_str!("../../../po/app-zh_CN.po")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    SimplifiedChinese,
}

impl Language {
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "en" => Some(Language::English),
            "zh_CN" => Some(Language::SimplifiedChinese),
            _ => None,
        }
    }
}

static CATALOG: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

pub fn set_language(language: Language) {
    let catalog = match language {
        Language::English => None,
        Language::SimplifiedChinese => Some(ZH_CN.iter().flat_map(|text| parse_po(text)).collect()),
    };
    *CATALOG.write().expect("catalog lock") = catalog;
}

/// The language set last (English until `set_language` is called).
pub fn language() -> Language {
    match CATALOG.read().expect("catalog lock").is_some() {
        true => Language::SimplifiedChinese,
        false => Language::English,
    }
}

/// The language the environment asks for, following gettext's precedence.
pub fn detect() -> Language {
    let wanted = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| env::var(name).ok().filter(|v| !v.is_empty()))
        .next()
        .unwrap_or_default();
    // LANGUAGE may list several languages; the first we have wins.
    for entry in wanted.split(':') {
        let tag = entry.split(['.', '@']).next().unwrap_or_default();
        match tag {
            "zh_CN" | "zh_SG" | "zh" | "zh_Hans" => return Language::SimplifiedChinese,
            _ if tag.starts_with("en") => return Language::English,
            _ => {}
        }
    }
    Language::English
}

pub fn tr(msgid: &str) -> String {
    CATALOG
        .read()
        .expect("catalog lock")
        .as_ref()
        .and_then(|catalog| catalog.get(msgid))
        .cloned()
        .unwrap_or_else(|| msgid.to_owned())
}

/// Translates a message containing `{}` placeholders, filling them in order.
pub fn trf(msgid: &str, args: &[&str]) -> String {
    let mut out = tr(msgid);
    for arg in args {
        if let Some(at) = out.find("{}") {
            out.replace_range(at..at + 2, arg);
        }
    }
    out
}

/// msgid → msgstr for every translated entry (the header and empty msgstr are skipped).
pub fn parse_po(text: &str) -> HashMap<String, String> {
    #[derive(PartialEq)]
    enum Field {
        None,
        Id,
        Str,
    }
    let mut out = HashMap::new();
    let (mut id, mut string, mut field) = (String::new(), String::new(), Field::None);
    let mut flush = |id: &mut String, string: &mut String| {
        if !id.is_empty() && !string.is_empty() {
            out.insert(std::mem::take(id), std::mem::take(string));
        }
        id.clear();
        string.clear();
    };
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("msgid ") {
            flush(&mut id, &mut string);
            id = unquote(rest);
            field = Field::Id;
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            string = unquote(rest);
            field = Field::Str;
        } else if line.starts_with('"') {
            match field {
                Field::Id => id.push_str(&unquote(line)),
                Field::Str => string.push_str(&unquote(line)),
                Field::None => {}
            }
        } else if line.is_empty() || line.starts_with('#') {
            field = Field::None;
        }
    }
    flush(&mut id, &mut string);
    out
}

fn unquote(quoted: &str) -> String {
    let inner = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(quoted);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiline_entries_and_skips_header_and_untranslated() {
        let po = r#"
msgid ""
msgstr ""
"Language: zh_CN\n"

# comment
msgid "Gap between windows"
msgstr "窗口间距"

msgid ""
"Two "
"lines"
msgstr "两\n行 \"引号\""

msgid "Untranslated"
msgstr ""
"#;
        let map = parse_po(po);
        assert_eq!(map.len(), 2);
        assert_eq!(map["Gap between windows"], "窗口间距");
        assert_eq!(map["Two lines"], "两\n行 \"引号\"");
    }

    #[test]
    fn fills_placeholders_in_order() {
        assert_eq!(trf("{} of {}", &["1", "2"]), "1 of 2");
    }

    /// The string literals passed to `tr`/`trf` in a source file.
    fn literals(source: &str) -> Vec<String> {
        let mut found = Vec::new();
        for start in ["tr(\"", "trf(\""] {
            for (at, _) in source.match_indices(start) {
                let rest = &source[at + start.len()..];
                let mut text = String::new();
                let mut chars = rest.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => text.push(chars.next().unwrap()),
                        c => text.push(c),
                    }
                }
                found.push(text);
            }
        }
        found
    }

    /// Every interface string and every page, group, label, description and value name has a
    /// Chinese translation.
    #[test]
    fn everything_shown_is_translated() {
        let catalog: HashMap<String, String> = ZH_CN.iter().flat_map(|text| parse_po(text)).collect();
        let sources = [
            include_str!("state.rs"),
            include_str!("values.rs"),
            include_str!("keybinds.rs"),
            include_str!("../../app/src/app.rs"),
            include_str!("../../app/src/keybinds.rs"),
            include_str!("../../app/src/lists.rs"),
            include_str!("../../app/src/main.rs"),
            include_str!("../../app/src/optional.rs"),
            include_str!("../../app/src/selftest.rs"),
            include_str!("../../app/src/pages.rs"),
            include_str!("../../app/src/rows.rs"),
            include_str!("../../app/src/window.rs"),
            include_str!("../../tui/src/app.rs"),
            include_str!("../../tui/src/main.rs"),
            include_str!("../../tui/src/view.rs"),
        ];
        let mut wanted: Vec<String> = sources.iter().flat_map(|s| literals(s)).collect();
        // Strings the terminal interface keeps in tables and translates later.
        let quoted = |block: &str| -> Vec<String> { block.split('"').skip(1).step_by(2).map(str::to_owned).collect() };
        let between = |source: &'static str, start: &str| source[source.find(start).unwrap()..].split("];").next().unwrap().to_owned();
        wanted.extend(quoted(&between(include_str!("../../tui/src/app.rs"), "pub const FORM_FIELDS")).into_iter().skip(1));
        wanted.extend(quoted(&between(include_str!("../../tui/src/view.rs"), "let rows = [")).into_iter().skip(1).step_by(2));
        wanted.extend(crate::catalog::load_actions().into_iter().map(|a| a.summary));
        let meta = crate::meta::Meta::load().unwrap();
        for page in &meta.page {
            wanted.push(page.title.clone());
            for group in &page.group {
                wanted.push(group.title.clone());
                wanted.extend(group.description.clone());
                for item in &group.items {
                    wanted.push(item.label.clone());
                    wanted.extend(item.description.clone());
                    wanted.extend(item.value_labels.values().cloned());
                }
            }
        }
        let mut missing: Vec<String> = wanted.into_iter().filter(|m| !catalog.contains_key(m)).collect();
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "untranslated: {missing:#?}");
    }
}
