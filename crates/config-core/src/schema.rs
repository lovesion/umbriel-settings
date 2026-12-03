use crate::KeySegment;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Schema {
    pub version: String,
    pub revision: Option<String>,
    pub options: Vec<OptionEntry>,
}

// schema.cpp:49-77 omits each optional field independently.
#[derive(Clone, Debug, Deserialize)]
pub struct OptionEntry {
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub values: Option<Vec<String>>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub format: Option<String>,
    pub default: Option<serde_json::Value>,
}

impl Schema {
    pub fn parse(source: &str) -> Result<Self, String> {
        serde_json::from_str(source).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TemplateSegment {
    Literal(String),
    Name,
    Element,
}

#[derive(Clone, Debug)]
pub struct PathTemplate(Vec<TemplateSegment>);

impl PathTemplate {
    pub fn parse(path: &str) -> Result<Self, String> {
        let mut segments = Vec::new();
        for word in path.split('.') {
            let name = word.strip_suffix("[]").unwrap_or(word);
            let segment = if name == "<name>" {
                TemplateSegment::Name
            } else if !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                TemplateSegment::Literal(name.to_owned())
            } else {
                return Err(format!("invalid schema path {path:?} at segment {word:?}"));
            };
            segments.push(segment);
            if name != word {
                segments.push(TemplateSegment::Element);
            }
        }
        Ok(Self(segments))
    }

    pub fn matches(&self, concrete: &[KeySegment]) -> bool {
        self.0.len() == concrete.len() && self.matches_prefix(concrete)
    }

    /// Whether `concrete` starts with a path this template describes.
    pub fn matches_prefix(&self, concrete: &[KeySegment]) -> bool {
        concrete.len() >= self.0.len()
            && self.0.iter().zip(concrete).all(|(template, part)| match (template, part) {
                (TemplateSegment::Literal(s), KeySegment::Key(k)) => s == k,
                (TemplateSegment::Name, KeySegment::Key(_)) => true,
                (TemplateSegment::Element, KeySegment::Index(_)) => true,
                _ => false,
            })
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The concrete path for this template, taking each `<name>` and `[]` from `prefix` at the
    /// same position (which must already match the template up to its own length).
    pub fn instantiate(&self, prefix: &[KeySegment]) -> Vec<KeySegment> {
        self.0
            .iter()
            .enumerate()
            .map(|(i, segment)| match (segment, prefix.get(i)) {
                (TemplateSegment::Literal(s), _) => KeySegment::Key(s.clone()),
                (_, Some(part)) => part.clone(),
                (TemplateSegment::Name, None) => KeySegment::Key(String::new()),
                (TemplateSegment::Element, None) => KeySegment::Index(0),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instantiates_names_and_indices_from_a_prefix() {
        let t = PathTemplate::parse("window_rule[].match.app_id").unwrap();
        let prefix = ["window_rule".into(), KeySegment::Index(3)];
        assert!(PathTemplate::parse("window_rule[]").unwrap().matches(&prefix));
        assert_eq!(t.instantiate(&prefix), vec!["window_rule".into(), KeySegment::Index(3), "match".into(), "app_id".into()]);
        let t = PathTemplate::parse("output.<name>.scale").unwrap();
        assert_eq!(t.instantiate(&["output".into(), "DP-1".into()]), vec!["output".into(), "DP-1".into(), "scale".into()]);
        assert!(t.matches_prefix(&["output".into(), "DP-1".into(), "scale".into()]));
    }
}
