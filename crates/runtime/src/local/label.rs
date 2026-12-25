//! The name and the value of a local node, as a person reads them.

use elench_core::Node;
use serde_json::Value;

use super::{Data, Key, Payload, formula};

pub(crate) struct Label {
    /// `fact`, `conclusion`, `list` (the record IDs of a document) or `formula`.
    pub kind: &'static str,
    pub title: String,
    pub text: String,
    /// The value is absent: a removed field, or an output that needs one.
    pub absent: bool,
}

fn output(name: &str, arg: Option<&str>) -> String {
    arg.map_or_else(|| name.into(), |arg| format!("{name}({arg})"))
}

fn title(key: &Key) -> (&'static str, String) {
    match key {
        // The document with no name has the saved formulas.
        Key::Field {
            document, record, ..
        } if document.is_empty() => {
            let title = match serde_json::from_str(record) {
                Ok(Key::Output { name, arg }) => output(&name, arg.as_deref()),
                _ => record.clone(),
            };
            ("formula", title)
        }
        Key::Field {
            document,
            record,
            field,
        } => ("fact", format!("{document} / {record} / {field}")),
        Key::Rows { document } => ("list", document.clone()),
        Key::Output { name, arg } => ("conclusion", output(name, arg.as_deref())),
    }
}

/// `None` for a node that no local engine wrote.
pub(crate) fn label(node: &Node) -> Option<Label> {
    let Payload { key, data } = serde_json::from_str(&node.text).ok()?;
    let (kind, title_text) = title(&key);
    let (text, absent) = match &data {
        Data::Missing => ("removed".into(), true),
        Data::Value(value) => match formula::missing(value) {
            Some(gap) => {
                let gap = serde_json::from_value(gap.clone()).ok();
                let gap = gap.map_or_else(String::new, |key: Key| title(&key).1);
                (format!("needs {gap}"), true)
            }
            None => match value {
                Value::String(text) => (text.clone(), false),
                other => (other.to_string(), false),
            },
        },
    };
    Some(Label {
        kind,
        title: title_text,
        text,
        absent,
    })
}
