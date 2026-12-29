//! The sources of a note. A note keeps a digest of each source value, and a read compares it
//! with the present value. Thus nothing marks a note, and a source that gets its old value
//! again makes the note current again.

use std::collections::{BTreeMap, BTreeSet};

use LocalError::Invalid;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::notes::DOCUMENT;
use elench_core::{EvidenceGraph, NodeId};

use super::{Data, Key, LocalEngine, LocalError, State, formula};

const SHOWN: usize = 100;

/// A source as the caller names it.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Source {
    Output(Output),
    Cell(Cell),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Output {
    output: String,
    arg: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cell {
    document: String,
    record: String,
    /// Without a field, the source is each present field of the record.
    field: Option<String>,
}

/// A source and its value when the note was saved.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Link {
    pub source: Key,
    /// The value for a person. A long value is cut, so only the digest is exact.
    pub was: Value,
    digest: String,
}

/// A note with a source that is not the same as before.
#[derive(Debug, Serialize)]
pub(crate) struct Stale {
    pub note: String,
    pub title: String,
    pub changes: Vec<Value>,
}

type Result<T> = std::result::Result<T, LocalError>;

fn digest(value: &Value) -> String {
    blake3::hash(value.to_string().as_bytes()).to_hex()[..16].to_string()
}

fn shown(value: &Value) -> Value {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), String::from);
    match text.char_indices().nth(SHOWN) {
        Some((end, _)) => json!(format!("{}…", &text[..end])),
        None => value.clone(),
    }
}

fn link(source: Key, value: &Value) -> Link {
    Link {
        source,
        was: shown(value),
        digest: digest(value),
    }
}

const ABSENT: LocalError =
    Invalid("a source in `uses` has no value: read its name with elench_search");

/// The present value of a source. An output with no value is as absent as a removed field.
fn read_source(engine: &LocalEngine, key: &Key) -> Result<Option<Value>> {
    match engine.get(key) {
        Err(LocalError::Dirty) => Err(Invalid(
            "an output in `uses` is out of date: call elench_recompute_dirty first",
        )),
        value => Ok(value?.filter(|value| formula::missing(value).is_none())),
    }
}

/// The links of the note `id` to the sources that its writer names.
pub(super) fn resolve(engine: &LocalEngine, id: &str, sources: Vec<Source>) -> Result<Vec<Link>> {
    let mut links = BTreeMap::new();
    for source in sources {
        let keys = match source {
            Source::Output(Output { output, arg }) => vec![Key::Output { name: output, arg }],
            Source::Cell(Cell {
                document,
                record,
                field,
            }) => {
                if document == DOCUMENT && record == id {
                    return Err(Invalid("a note cannot be its own source"));
                }
                if let Some(field) = field {
                    vec![Key::field(&document, &record, &field)]
                } else {
                    let fields = engine.records(&document)?.remove(&record).ok_or(ABSENT)?;
                    let names = fields.keys();
                    names
                        .map(|name| Key::field(&document, &record, name))
                        .collect()
                }
            }
        };
        for key in keys {
            let value = read_source(engine, &key)?.filter(|_| formula::visible(&key));
            links.insert(key.clone(), link(key, &value.ok_or(ABSENT)?));
        }
    }
    Ok(links.into_values().collect())
}

/// The links of the version before, with the present values. The writer saw these values,
/// because the note was marked. A removed source has no value to compare.
pub(super) fn renew(engine: &LocalEngine, old: Vec<Link>) -> Result<Vec<Link>> {
    let mut links = Vec::new();
    for Link { source, .. } in old {
        if let Some(value) = read_source(engine, &source)? {
            links.push(link(source, &value));
        }
    }
    Ok(links)
}

/// The links in the field `uses`. A caller can have a different field with this name.
pub(crate) fn parse(uses: &Value) -> Vec<Link> {
    serde_json::from_value(uses.clone()).unwrap_or_default()
}

/// The differences between the links and the present values that `read` gives.
fn changes(
    links: Vec<Link>,
    read: &mut impl FnMut(&Key) -> Result<Option<Value>>,
    seen: &mut BTreeSet<String>,
) -> Result<Vec<Value>> {
    let mut found = Vec::new();
    for Link {
        source,
        was,
        digest: old,
    } in links
    {
        let mut change = json!({ "source": source, "was": was });
        match read(&source) {
            Err(LocalError::Dirty) => change["dirty"] = json!(true),
            Err(error) => return Err(error),
            Ok(value)
                if value
                    .as_ref()
                    .is_none_or(|value| formula::missing(value).is_some()) =>
            {
                change["removed"] = json!(true);
            }
            Ok(Some(value)) if digest(&value) != old => change["now"] = shown(&value),
            // The text of a note that is itself out of date is not a good source.
            Ok(_) => match &source {
                Key::Field {
                    document, record, ..
                } if document == DOCUMENT
                    && seen.insert(record.clone())
                    && !changes(links_of(record, read)?, read, seen)?.is_empty() =>
                {
                    change["dirty"] = json!(true);
                }
                _ => continue,
            },
        }
        found.push(change);
    }
    Ok(found)
}

fn links_of(note: &str, read: &mut impl FnMut(&Key) -> Result<Option<Value>>) -> Result<Vec<Link>> {
    let uses = read(&Key::field(DOCUMENT, note, "uses"))?;
    Ok(uses.map_or_else(Vec::new, |uses| parse(&uses)))
}

/// The notes with a changed source.
// ponytail: this reads `uses` of each note. Keep an index from a source to its notes if a
// memory with very many notes is too slow.
pub(crate) fn stale(mut read: impl FnMut(&Key) -> Result<Option<Value>>) -> Result<Vec<Stale>> {
    let ids = read(&Key::rows(DOCUMENT))?.unwrap_or_else(|| json!([]));
    let mut found = Vec::new();
    for note in ids
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let links = links_of(note, &mut read)?;
        if links.is_empty() {
            continue;
        }
        let mut seen = BTreeSet::from([note.to_string()]);
        let changes = changes(links, &mut read, &mut seen)?;
        if !changes.is_empty() {
            let title = read(&Key::field(DOCUMENT, note, "title"))?;
            let title = title
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            found.push(Stale {
                note: note.into(),
                title,
                changes,
            });
        }
    }
    Ok(found)
}

/// The title of each note with a changed source, in a graph with no engine.
pub(crate) fn stale_titles(graph: &EvidenceGraph) -> Result<BTreeMap<NodeId, Vec<Value>>> {
    // Most memories have no such note, and to read all values again is slow.
    let key = serde_json::to_string(&Key::field(DOCUMENT, "", "uses"))?;
    let (start, end) = key.split_once("\"\"").unwrap_or_default();
    let has_uses = |text: &str| text.contains(start) && text.contains(end);
    if !graph.nodes().any(|(_, node)| has_uses(&node.text)) {
        return Ok(BTreeMap::new());
    }
    let state = State::restore(graph.clone())?;
    let notes = stale(|key| {
        let Some(&id) = state.current.get(key) else {
            return Ok(None);
        };
        if state.is_dirty(id) {
            return Err(LocalError::Dirty);
        }
        Ok(match state.payload(id)?.data {
            Data::Missing => None,
            Data::Value(value) => Some(value),
        })
    })?;
    let title = |note: &str| {
        state
            .current
            .get(&Key::field(DOCUMENT, note, "title"))
            .copied()
    };
    Ok(notes
        .into_iter()
        .filter_map(|stale| Some((title(&stale.note)?, stale.changes)))
        .collect())
}
