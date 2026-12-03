//! Converting between TOML values and the JSON and text forms the interfaces use.

use crate::i18n::{tr, trf};
use std::path::Path;
use toml_edit::Value;
use umbriel_config_core::schema::OptionEntry;

pub fn json_to_toml(json: &serde_json::Value) -> Option<Value> {
    Some(match json {
        serde_json::Value::Bool(b) => Value::from(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::from(i),
            None => Value::from(n.as_f64()?),
        },
        serde_json::Value::String(s) => Value::from(s.as_str()),
        serde_json::Value::Array(items) => {
            let mut array = toml_edit::Array::new();
            for item in items {
                array.push(json_to_toml(item)?);
            }
            Value::Array(array)
        }
        serde_json::Value::Object(map) => {
            let mut table = toml_edit::InlineTable::new();
            for (k, v) in map {
                table.insert(k, json_to_toml(v)?);
            }
            Value::InlineTable(table)
        }
        serde_json::Value::Null => return None,
    })
}

/// A value as it would be written in TOML, without surrounding whitespace or comments.
pub fn literal(value: &Value) -> String {
    let mut value = value.clone();
    value.decor_mut().clear();
    value.to_string()
}

pub fn parse_literal(text: &str) -> Result<Value, String> {
    let doc: toml_edit::DocumentMut = format!("v = {text}").parse().map_err(|e: toml_edit::TomlError| e.message().to_owned())?;
    doc.get("v").and_then(|v| v.as_value()).cloned().ok_or_else(|| tr("Not a value"))
}

/// A value to start a newly added setting with.
pub fn initial_value(entry: &OptionEntry) -> Value {
    if let Some(v) = entry.default.as_ref().and_then(json_to_toml) {
        return v;
    }
    match entry.kind.as_str() {
        "bool" => Value::from(false),
        "int" | "int_or_string" => Value::from(entry.min.map(|m| m as i64).unwrap_or(0)),
        "float" | "float_or_table" => Value::from(entry.min.unwrap_or(0.0)),
        "enum" | "enum_or_array" => Value::from(entry.values.as_ref().and_then(|v| v.first()).cloned().unwrap_or_default()),
        "color" => Value::from("#ffffffff"),
        k if k.ends_with("_array") => Value::Array(toml_edit::Array::new()),
        _ => Value::from(""),
    }
}

pub fn display_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// How free text becomes a TOML value for a given schema type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextMode {
    /// A plain string; `[`/`{` switches to a TOML literal for types that also take arrays or tables.
    StringFirst,
    /// An integer if it parses as one, otherwise a string.
    IntOrString,
    /// Always a TOML literal.
    Literal,
}

pub fn text_mode(kind: &str) -> TextMode {
    match kind {
        "string" | "string_or_string_array" | "string_or_table" | "enum_or_array" | "color" | "enum" => TextMode::StringFirst,
        "int_or_string" | "int_or_string_array" => TextMode::IntOrString,
        _ => TextMode::Literal,
    }
}

pub fn text_of(value: &Value, mode: TextMode) -> String {
    match (value, mode) {
        (Value::String(s), TextMode::StringFirst | TextMode::IntOrString) => s.value().clone(),
        _ => literal(value),
    }
}

pub fn value_of(text: &str, mode: TextMode) -> Result<Value, String> {
    let trimmed = text.trim_start();
    match mode {
        TextMode::Literal => parse_literal(text),
        _ if trimmed.starts_with('[') || trimmed.starts_with('{') => parse_literal(text),
        TextMode::IntOrString => Ok(text.trim().parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::from(text))),
        TextMode::StringFirst => Ok(Value::from(text)),
    }
}

/// A number typed for an `int` or `float` setting, checked against the schema range.
pub fn number_of(text: &str, entry: &OptionEntry) -> Result<Value, String> {
    let number: f64 = text.trim().parse().map_err(|_| trf("Not a number: {}", &[text]))?;
    let (min, max) = (entry.min.unwrap_or(f64::NEG_INFINITY), entry.max.unwrap_or(f64::INFINITY));
    if number < min || number > max {
        return Err(trf("Allowed range: {} to {}", &[&min.to_string(), &max.to_string()]));
    }
    if entry.kind == "int" {
        if number.fract() != 0.0 {
            return Err(trf("Not a whole number: {}", &[text]));
        }
        return Ok(Value::from(number as i64));
    }
    Ok(Value::from(number))
}

/// `#rrggbb` or `#rrggbbaa`.
pub fn is_hex_color(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|h| (h.len() == 6 || h.len() == 8) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trips_by_type() {
        assert_eq!(value_of("kitty", text_mode("string")).unwrap().as_str(), Some("kitty"));
        assert!(value_of("[\"a\", \"b\"]", text_mode("string_or_string_array")).unwrap().is_array());
        assert_eq!(value_of("3", text_mode("int_or_string")).unwrap().as_integer(), Some(3));
        assert_eq!(value_of("dynamic", text_mode("int_or_string")).unwrap().as_str(), Some("dynamic"));
        assert!(value_of("not toml", text_mode("float_array")).is_err());
        let v = value_of("[0.5, 1.0]", text_mode("float_array")).unwrap();
        assert_eq!(text_of(&v, text_mode("float_array")), "[0.5, 1.0]");
    }

    #[test]
    fn numbers_respect_type_and_range() {
        let entry = OptionEntry { path: "x".into(), kind: "int".into(), values: None, min: Some(0.0), max: Some(10.0), format: None, default: None };
        assert_eq!(number_of("4", &entry).unwrap().as_integer(), Some(4));
        assert!(number_of("4.5", &entry).is_err());
        assert!(number_of("11", &entry).is_err());
        let float = OptionEntry { kind: "float".into(), ..entry };
        assert_eq!(number_of("4.5", &float).unwrap().as_float(), Some(4.5));
    }
}
