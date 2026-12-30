//! Notes in free text: the records of the document `notes`. Thus a note has versions, and
//! a formula, the dashboard and a rollback use it as each other record.

use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use LocalError::Invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::links::{self, Link, Source as Uses};
use super::search::{each_stem, stems};
use super::{BTreeMap, Data, Key, LocalEngine, LocalError, Payload, Records, Value};
use crate::retrieval::tokens;

pub(super) const DOCUMENT: &str = "notes";
const SIMILAR: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Decision,
    Preference,
    Fix,
    Fact,
    /// What one task did. Only a hook writes it.
    Summary,
}

/// Who wrote a note.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Source {
    Agent,
    Auto,
    Import,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NewNote {
    title: String,
    text: String,
    kind: Kind,
    replaces: Option<String>,
    /// The data that the text is about. Without a value, a new version keeps the sources.
    uses: Option<Vec<Uses>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Note {
    title: String,
    text: String,
    kind: Kind,
    source: Source,
    /// The day, as `2026-12-29`.
    #[serde(default = "today")]
    saved: String,
    /// The session of the agent that made the note. Only a hook knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    uses: Vec<Link>,
}

/// The day in UTC, from the count of the days since 1970-01-01.
fn date(days: i64) -> String {
    // The years start on March 1 here, so that a leap day is the last day of its year.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    format!("{:04}-{month:02}-{day:02}", year + era * 400 + next)
}

fn today() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let days = now.map_or(0, |time| time.as_secs() / 86_400);
    date(i64::try_from(days).unwrap_or(0))
}

/// Two titles with these equal words are one note.
fn words(title: &str) -> Vec<String> {
    tokens(title)
}

fn title(fields: &BTreeMap<String, Value>) -> &str {
    fields.get("title").and_then(Value::as_str).unwrap_or("")
}

fn text(fields: &BTreeMap<String, Value>) -> &str {
    fields.get("text").and_then(Value::as_str).unwrap_or("")
}

fn has_kind(fields: &BTreeMap<String, Value>, kind: Kind) -> bool {
    fields.get("kind") == Some(&json!(kind))
}

impl Note {
    fn check(&self) -> Result<(), LocalError> {
        if words(&self.title).is_empty() || self.text.trim().is_empty() {
            return Err(Invalid("a note needs a title and a text"));
        }
        Ok(())
    }

    fn fields(&self) -> Result<BTreeMap<String, Value>, LocalError> {
        Ok(serde_json::from_value(json!(self))?)
    }
}

impl LocalEngine {
    /// The records of a document with their present fields.
    pub(super) fn records(&self, document: &str) -> Result<Records, LocalError> {
        let ids = self.get(&Key::rows(document))?.unwrap_or_else(|| json!([]));
        let ids: Vec<String> = serde_json::from_value(ids)?;
        let mut records: Records = ids.into_iter().map(|id| (id, BTreeMap::new())).collect();
        for (record, field, id) in self.state.current.document_entries(document) {
            if let Some(fields) = records.get_mut(record)
                && let Some(value) = self.value(id)?
            {
                fields.insert(field.into(), value);
            }
        }
        Ok(records)
    }
}

/// The next free ID. The ID of a removed note is not free: an old text can refer to it.
fn next_id(engine: &LocalEngine) -> u64 {
    let keys = engine.state.current.document_fields(DOCUMENT);
    let used = keys.filter_map(|key| match key {
        Key::Field { record, .. } => record.strip_prefix('n')?.parse::<u64>().ok(),
        _ => None,
    });
    used.max().unwrap_or(0) + 1
}

/// How many of 100 words of a title the other note has. One equal word is an accident.
fn part(shared: usize, title: usize) -> usize {
    if shared < 2 { 0 } else { 100 * shared / title }
}

/// The notes that can be an old version of a new one: one of the two has half of the words
/// of the title of the other. The agent decides if it is the same subject.
fn similar(records: &Records, id: &str) -> Vec<Value> {
    // A fix and a summary are history: a later one does not make them wrong.
    let is_history = |fields: &BTreeMap<String, Value>| {
        has_kind(fields, Kind::Fix) || has_kind(fields, Kind::Summary)
    };
    let Some(new) = records.get(id).filter(|new| !is_history(new)) else {
        return Vec::new();
    };
    let new_title: BTreeSet<String> = stems(title(new)).into_iter().collect();
    let mut new_words = new_title.clone();
    new_words.extend(stems(text(new)));
    let new_title: Vec<String> = new_title.into_iter().collect();
    let score = |old: &BTreeMap<String, Value>| {
        let old_title: BTreeSet<String> = stems(title(old)).into_iter().collect();
        let mut has = vec![false; new_title.len()];
        let mut see = |word: &str| {
            if let Some(place) = new_title.iter().position(|other| other == word) {
                has[place] = true;
            }
        };
        each_stem(title(old), &mut see);
        each_stem(text(old), &mut see);
        let in_new = old_title.intersection(&new_words).count();
        let in_old = has.into_iter().filter(|has| *has).count();
        part(in_new, old_title.len()).max(part(in_old, new_title.len()))
    };
    let mut found: Vec<_> = records
        .iter()
        .filter(|(other, fields)| *other != id && !is_history(fields))
        .map(|(other, fields)| (score(fields), other, title(fields)))
        .filter(|(score, ..)| *score >= 50)
        .collect();
    found.sort_by_key(|(score, other, _)| (std::cmp::Reverse(*score), *other));
    found
        .into_iter()
        .take(SIMILAR)
        .map(|(_, note, title)| json!({ "note": note, "title": title }))
        .collect()
}

/// A note with the title of a current note is a new version of it. With `replaces`, it is
/// a new version of the note that `replaces` names.
pub(super) fn save(engine: &mut LocalEngine, new: NewNote) -> Result<Value, LocalError> {
    let mut note = Note {
        title: new.title,
        text: new.text,
        kind: new.kind,
        source: Source::Agent,
        saved: today(),
        session: None,
        uses: Vec::new(),
    };
    note.check()?;
    let mut records = engine.records(DOCUMENT)?;
    let same = records
        .iter()
        .find(|(_, fields)| {
            !has_kind(fields, Kind::Summary) && words(title(fields)) == words(&note.title)
        })
        .map(|(id, _)| id.clone());
    if let Some(old) = &new.replaces {
        if !records.contains_key(old) {
            return Err(Invalid("`replaces` is not the ID of a current note"));
        }
        // The new text was saved as a note of its own before the agent saw the old one.
        if let Some(same) = same.as_ref().filter(|same| *same != old) {
            records.remove(same);
        }
    }
    let known = new.replaces.or(same);
    let is_new = known.is_none();
    let id = known.unwrap_or_else(|| format!("n{}", next_id(engine)));
    note.uses = if let Some(sources) = new.uses {
        links::resolve(engine, &id, sources)?
    } else {
        let old = records.get(&id).and_then(|fields| fields.get("uses"));
        links::renew(engine, old.map_or_else(Vec::new, links::parse))?
    };
    records.insert(id.clone(), note.fields()?);
    let similar = if is_new {
        similar(&records, &id)
    } else {
        vec![]
    };
    let changes = engine.ingest_document(DOCUMENT, records)?;
    let mut result = json!({ "note": id, "is_new": is_new, "generation": changes.generation });
    if !similar.is_empty() {
        result["similar"] = json!(similar);
    }
    if !changes.dirty.is_empty() {
        result["dirty"] = json!(changes.dirty);
    }
    Ok(result)
}

pub(super) fn forget(engine: &mut LocalEngine, note: &str) -> Result<Value, LocalError> {
    let mut records = engine.records(DOCUMENT)?;
    if records.remove(note).is_none() {
        return Err(Invalid("this is not the ID of a current note"));
    }
    let changes = engine.ingest_document(DOCUMENT, records)?;
    Ok(json!({ "note": note, "generation": changes.generation, "dirty": changes.dirty }))
}

/// Adds the notes that a program made, in one generation. A title that the store has or had
/// is not added: a person or an agent can have replaced or removed that note. Only a summary
/// is a new version of the current summary with its title, because its task continued.
/// `saved` has the IDs of the notes that the agent saved itself in `session`.
pub(super) fn add(
    engine: &mut LocalEngine,
    notes: Vec<Note>,
    session: Option<&str>,
    saved: &[String],
) -> Result<Value, LocalError> {
    let mut titles = BTreeSet::new();
    let mut summaries = BTreeSet::new();
    for (_, node) in engine.graph().nodes() {
        let Payload { key, data } = serde_json::from_str(&node.text)?;
        if let (
            Key::Field {
                document,
                record,
                field,
            },
            Data::Value(Value::String(value)),
        ) = (key, data)
            && document == DOCUMENT
        {
            match field.as_str() {
                "title" => {
                    titles.insert((record, words(&value)));
                }
                "kind" if value == "summary" => {
                    summaries.insert(record);
                }
                _ => {}
            }
        }
    }
    // A task and a decision can have the same title. They are two notes.
    let mut known: BTreeSet<(bool, Vec<String>)> = titles
        .into_iter()
        .map(|(record, title)| (summaries.contains(&record), title))
        .collect();
    let mut records = engine.records(DOCUMENT)?;
    let (mut next, mut added, mut updated) = (next_id(engine), Vec::new(), Vec::new());
    let count = notes.len();
    let mut is_linked = false;
    if let Some(session) = session {
        for id in saved {
            if let Some(fields) = records.get_mut(id) {
                let old = fields.insert("session".into(), json!(session));
                is_linked |= old != Some(json!(session));
            }
        }
    }
    for mut note in notes {
        note.check()?;
        note.session = session.map(String::from);
        let is_summary = note.kind == Kind::Summary;
        let old = records.iter_mut().find(|(_, fields)| {
            is_summary
                && has_kind(fields, Kind::Summary)
                && words(title(fields)) == words(&note.title)
        });
        if let Some((id, fields)) = old {
            if fields.get("text") != Some(&json!(note.text)) {
                *fields = note.fields()?;
                updated.push(id.clone());
            }
        } else if known.insert((is_summary, words(&note.title))) {
            let id = format!("n{next}");
            records.insert(id.clone(), note.fields()?);
            added.push(id);
            next += 1;
        }
    }
    let skipped = count - added.len() - updated.len();
    if skipped < count || is_linked {
        engine.ingest_document(DOCUMENT, records)?;
    }
    Ok(json!({
        "added": added,
        "updated": updated,
        "skipped": skipped,
        "generation": engine.head_generation(),
    }))
}

/// The contents of a store in short: the title of each note, the size of each other
/// document, and the outputs that are out of date.
pub(super) fn overview(engine: &LocalEngine) -> Result<Value, LocalError> {
    let mut stale: BTreeMap<String, Vec<Value>> = links::stale(|key| engine.get(key))?
        .into_iter()
        .map(|stale| (stale.note, stale.changes))
        .collect();
    let mut notes: Vec<Value> = Vec::new();
    for (id, mut fields) in engine.records(DOCUMENT)? {
        fields.remove("text");
        fields.remove("uses");
        if let Some(changes) = stale.remove(&id) {
            fields.insert("changes".into(), json!(changes));
        }
        fields.insert("note".into(), json!(id));
        notes.push(json!(fields));
    }
    let mut documents = BTreeMap::new();
    for name in engine.state.current.documents() {
        if name != DOCUMENT
            && let Some(Value::Array(ids)) = engine.get(&Key::rows(name))?
        {
            documents.insert(name, ids.len());
        }
    }
    Ok(json!({
        "generation": engine.head_generation(),
        "notes": notes,
        "documents": documents,
        "outputs": engine.state.current.output_keys().count(),
        "dirty": engine.dirty()?,
    }))
}

#[cfg(test)]
mod tests;
