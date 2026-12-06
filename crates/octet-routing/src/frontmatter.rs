//! The header of a markdown file: the `key: value` lines between two `---`
//! lines at its top, as agent, skill and command files have them.

/// A markdown file taken apart.
pub(crate) struct Document {
    /// The header's fields that have a value, keys in lower case, in the
    /// order they were written.
    pub fields: Vec<(String, String)>,
    /// Everything after the header, without blank lines around it.
    pub body: String,
}

impl Document {
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str())
    }
}

/// Take a file apart. A file without a header is all body; a header that is
/// never closed makes the file unreadable (`None`).
pub(crate) fn read(text: &str) -> Option<Document> {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    let mut fields: Vec<(String, String)> = Vec::new();
    if text.trim_start().starts_with("---") {
        // Skip blank lines up to and including the opening `---`.
        for line in lines.by_ref() {
            if line.trim() == "---" {
                break;
            }
        }
        let mut closed = false;
        for line in lines.by_ref() {
            if line.trim() == "---" {
                closed = true;
                break;
            }
            let continuation = line.starts_with([' ', '\t']);
            if continuation {
                if let Some((_, value)) = fields.last_mut() {
                    if !value.is_empty() {
                        value.push(' ');
                    }
                    value.push_str(line.trim().trim_start_matches("- "));
                }
                continue;
            }
            if let Some((key, value)) = line.split_once(':') {
                // `description: >` starts a block that continues on the lines below.
                let value = clean(value);
                let block = matches!(value.as_str(), ">" | "|" | ">-" | "|-");
                fields.push((key.trim().to_lowercase(), if block { String::new() } else { value }));
            }
        }
        if !closed {
            return None;
        }
    }
    let fields = fields
        .into_iter()
        .map(|(key, value)| (key, value.trim().to_string()))
        .filter(|(_, value)| !value.is_empty())
        .collect();
    let body: Vec<&str> = lines.collect();
    Some(Document { fields, body: body.join("\n").trim().to_string() })
}

/// A value as written: without a trailing `# comment` or surrounding quotes.
fn clean(value: &str) -> String {
    let value = value.trim();
    let quoted = (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
        || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2);
    if quoted {
        return value[1..value.len() - 1].to_string();
    }
    let value = value.split_once(" #").map_or(value, |(value, _)| value);
    let value = value.trim();
    value.strip_prefix('[').and_then(|v| v.strip_suffix(']')).unwrap_or(value).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_a_file_apart() {
        let file =
            read("\u{feff}---\nName: x\ndescription: >\n  two\n  lines\nempty:\n---\n\nBody.\n").unwrap();
        assert_eq!(file.field("name"), Some("x"));
        assert_eq!(file.field("description"), Some("two lines"));
        assert_eq!(file.field("empty"), None);
        assert_eq!(file.body, "Body.");

        let plain = read("Just text.\n").unwrap();
        assert!(plain.fields.is_empty());
        assert_eq!(plain.body, "Just text.");
        assert!(read("---\nname: x\nnever closed").is_none());
    }
}
