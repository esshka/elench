//! Search by words in a local store. A result is a full record or an output, not one field.

use serde_json::json;

use super::label::name_of;
use super::notes::DOCUMENT;
use super::{BTreeMap, Key, LocalEngine, LocalError, Value, formula, links};
use crate::retrieval::{Bm25Retriever, Counts, each_token, terms};

const MOST: usize = 50;
/// The most characters of one value in a result. `elench_field` gives the full value.
const SHORT: usize = 1000;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Record(String, String),
    Output(Key),
}

fn each_word(value: &Value, see: impl FnMut(&str)) {
    match value {
        Value::String(text) => each_stem(text, see),
        value => each_stem(&value.to_string(), see),
    }
}

/// Words that say nothing about a subject. A question has many of them, and a note that has
/// only these words of a question is not an answer.
const EMPTY: &[&str] = &[
    "a", "about", "after", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be",
    "been", "before", "but", "by", "can", "could", "did", "do", "does", "for", "from", "get",
    "had", "has", "have", "how", "i", "if", "in", "into", "is", "it", "its", "just", "me", "my",
    "no", "not", "now", "of", "on", "one", "only", "or", "our", "per", "s", "should", "so", "some",
    "t", "than", "that", "the", "their", "them", "then", "there", "these", "they", "this", "those",
    "to", "us", "use", "uses", "was", "we", "were", "what", "when", "where", "which", "who", "why",
    "will", "with", "would", "you", "your",
];

/// A short word as a number. The search compares each word of the memory with `EMPTY`, and to
/// compare texts there was a third of its time.
const fn number(word: &str) -> Option<u64> {
    let bytes = word.as_bytes();
    if bytes.len() > 8 {
        return None;
    }
    let (mut number, mut at) = (0, 0);
    while at < bytes.len() {
        number = number << 8 | bytes[at] as u64;
        at += 1;
    }
    Some(number)
}

const EMPTY_NUMBERS: [u64; EMPTY.len()] = {
    let (mut numbers, mut at) = ([0; EMPTY.len()], 0);
    while at < EMPTY.len() {
        numbers[at] = number(EMPTY[at]).expect("an empty word is short");
        at += 1;
    }
    numbers
};

/// The words that say something, with no usual ending: `timeouts` finds `timeout`, and
/// `caching` finds `cache`.
// ponytail: English endings only, and `running` does not find `run`. Use a real stemmer if a
// measured search needs more.
pub(super) fn each_stem(text: &str, mut see: impl FnMut(&str)) {
    each_token(text, |word| {
        if number(word).is_some_and(|number| EMPTY_NUMBERS.contains(&number)) {
            return;
        }
        if word.bytes().all(|byte| byte.is_ascii_lowercase()) {
            let is_name = ["ss", "us", "is"].iter().any(|end| word.ends_with(end));
            for ending in ["s", "ing", "ed", "ion", "e"] {
                // A short word has no ending: `string` is not a form of `str`.
                if word.ends_with(ending)
                    && word.len() >= ending.len() + if ending == "s" { 3 } else { 4 }
                    && !(ending == "s" && is_name)
                {
                    word.truncate(word.len() - ending.len());
                }
            }
        }
        see(word);
    });
}

pub(super) fn stems(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    each_stem(text, |word| words.push(word.to_string()));
    words
}

fn short(value: &Value) -> Value {
    let text = match value {
        Value::String(text) => text.clone(),
        value => value.to_string(),
    };
    match text.char_indices().nth(SHORT) {
        Some((end, _)) => json!(format!("{}…", &text[..end])),
        None => value.clone(),
    }
}

pub(super) fn search(engine: &LocalEngine, query: &str, limit: usize) -> Result<Value, LocalError> {
    if !(1..=MOST).contains(&limit) {
        return Err(LocalError::Invalid("limit must be from 1 to 50"));
    }
    let query = terms(&stems(query).join(" "));
    let mut places: Vec<(Place, Counts)> = Vec::new();
    let mut documents = BTreeMap::new();
    for name in engine.state.current.documents() {
        let records = engine.records(name)?;
        for (id, fields) in &records {
            let mut counts = Counts::new(&query);
            let mut see = |word: &str| counts.add(&query, word);
            each_stem(name, &mut see);
            each_stem(id, &mut see);
            for (field, value) in fields {
                // Almost all notes have this field, so its name would find each of them.
                if name == DOCUMENT && field == "session" {
                    continue;
                }
                each_stem(field, &mut see);
                if name == DOCUMENT && field == "uses" {
                    for link in links::parse(value) {
                        each_stem(&name_of(&link.source), &mut see);
                    }
                } else {
                    each_word(value, &mut see);
                }
            }
            places.push((Place::Record(name.into(), id.clone()), counts));
        }
        documents.insert(name, records);
    }
    for key in engine.state.current.output_keys() {
        let Key::Output { name, arg } = &key else {
            continue;
        };
        let mut counts = Counts::new(&query);
        let mut see = |word: &str| counts.add(&query, word);
        each_stem(name, &mut see);
        each_stem(arg.as_deref().unwrap_or(""), &mut see);
        if let Ok(Some(value)) = engine.get(&key) {
            each_word(&value, &mut see);
        }
        places.push((Place::Output(key), counts));
    }
    let mut stale: BTreeMap<String, Vec<Value>> = links::stale(|key| engine.get(key))?
        .into_iter()
        .map(|stale| (stale.note, stale.changes))
        .collect();
    let mut found = Vec::new();
    for (place, _) in Bm25Retriever::default().rank_counts(&places, limit) {
        found.push(match place {
            Place::Record(document, record) => {
                let fields = &documents[document.as_str()][record];
                let mut item = json!({ "document": document, "record": record });
                let is_uses = |name: &str| document == DOCUMENT && name == "uses";
                let shown: BTreeMap<_, _> = fields
                    .iter()
                    .filter(|(name, _)| !is_uses(name))
                    .map(|(name, value)| (name, short(value)))
                    .collect();
                item["fields"] = json!(shown);
                if let Some(uses) = fields.get("uses").filter(|_| document == DOCUMENT) {
                    let sources = links::parse(uses).into_iter().map(|link| link.source);
                    item["uses"] = json!(sources.collect::<Vec<_>>());
                    if let Some(changes) = stale.remove(record) {
                        item["changes"] = json!(changes);
                    }
                }
                item
            }
            Place::Output(key) => match engine.get(key) {
                Err(LocalError::Dirty) => json!({ "output": key, "dirty": true }),
                value => {
                    let value = value?.unwrap_or_default();
                    match formula::missing(&value) {
                        Some(field) => json!({ "output": key, "missing": field }),
                        None => json!({ "output": key, "value": short(&value) }),
                    }
                }
            },
        });
    }
    Ok(json!({ "items": found }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_empty_only_if_it_is_in_the_list() {
        assert!(EMPTY.iter().all(|word| stems(word).is_empty()));
        assert_eq!(stems("The thee, WOULD wouldn é"), ["thee", "wouldn", "é"]);
    }
}
