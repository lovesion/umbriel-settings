pub mod backend;
pub mod commit;
pub mod document;
pub mod edit;
pub mod provenance;
pub mod schema;
pub mod session;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeySegment {
    Key(String),
    Index(usize),
}

impl From<&str> for KeySegment {
    fn from(key: &str) -> Self {
        Self::Key(key.to_owned())
    }
}

pub fn format_path(path: &[KeySegment]) -> String {
    let mut out = String::new();
    for segment in path {
        match segment {
            KeySegment::Key(key) => {
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(&toml_edit::Key::new(key.as_str()).to_string());
            }
            KeySegment::Index(i) => out.push_str(&format!("[{i}]")),
        }
    }
    out
}
