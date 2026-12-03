use toml_edit::DocumentMut;

#[derive(Debug)]
pub struct SourceDocument {
    pub doc: DocumentMut,
    omit_final_newline: bool,
}

impl SourceDocument {
    pub fn parse(source: &str) -> Result<Self, String> {
        let doc = source.parse::<DocumentMut>().map_err(|e| e.to_string())?;
        Ok(Self {
            doc,
            omit_final_newline: !source.is_empty() && !source.ends_with('\n'),
        })
    }

    pub fn render(&self) -> String {
        let mut text = self.doc.to_string();
        // toml_edit ends every key-value line with '\n', even the last one.
        if self.omit_final_newline && text.ends_with('\n') {
            text.pop();
        }
        text
    }
}
