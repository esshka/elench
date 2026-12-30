//! Typed, offline operations for clients that send JSON instead of callbacks.
use super::{
    BTreeMap, Key, LazyLocalEngine, LocalEngine, LocalError, Recomputed, Records, Value, formula,
    links, notes,
};
use crate::redact::redact_json;
use LocalError::Invalid;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(untagged)]
enum Snapshot {
    Map(Records),
    Rows(Vec<BTreeMap<String, Value>>),
}

impl Snapshot {
    fn records(self) -> Result<Records, LocalError> {
        match self {
            Self::Map(records) => {
                if records.values().any(|fields| fields.contains_key("id")) {
                    return Err(Invalid("use the record key as the id"));
                }
                Ok(records)
            }
            Self::Rows(rows) => {
                let mut records = Records::new();
                for mut row in rows {
                    let Some(Value::String(id)) = row.remove("id") else {
                        return Err(Invalid("each record needs a string id"));
                    };
                    if records.insert(id, row).is_some() {
                        return Err(Invalid("duplicate record id"));
                    }
                }
                Ok(records)
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "operation",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Command {
    IngestDocument {
        document: String,
        records: Snapshot,
    },
    IngestDocuments {
        documents: BTreeMap<String, Snapshot>,
    },
    Patch {
        document: String,
        record: String,
        fields: BTreeMap<String, Value>,
        #[serde(default)]
        recompute: bool,
    },
    PatchMany {
        document: String,
        updates: Records,
        #[serde(default)]
        recompute: bool,
    },
    Field {
        document: String,
        record: String,
        field: String,
    },
    Keys {
        document: String,
    },
    Define {
        name: String,
        arg: Option<String>,
        formula: Value,
    },
    Get {
        name: String,
        arg: Option<String>,
    },
    Manifest {
        name: String,
        arg: Option<String>,
    },
    ListDocuments {},
    ListOutputs {
        offset: Option<usize>,
        limit: Option<usize>,
    },
    RecomputeDirty {},
    ListDirty {},
    BuildContextLock {},
    Status {},
    GraphStats {},
    Generations {},
    Rollback {
        target_gen: u64,
    },
    SaveNote(notes::NewNote),
    ForgetNote {
        note: String,
    },
    Search {
        query: String,
        limit: Option<usize>,
    },
    // The commands below are for the programs of Elench. The MCP server does not show them.
    AddNotes {
        notes: Vec<notes::Note>,
        session: Option<String>,
        #[serde(default)]
        saved: Vec<String>,
    },
    Overview {},
}

fn output(name: String, arg: Option<String>) -> Result<Key, LocalError> {
    if name.is_empty() {
        return Err(Invalid("empty output name"));
    }
    Ok(Key::Output { name, arg })
}

fn lookup(value: Option<Value>) -> Value {
    let mut result = json!({"found":value.is_some()});
    result["value"] = value.unwrap_or(Value::Null);
    result
}

fn answer(value: Option<Value>) -> Value {
    match value.as_ref().and_then(formula::missing) {
        Some(field) => json!({"found":false,"value":null,"missing":field}),
        None => lookup(value),
    }
}

fn catalog(engine: &LocalEngine, offset: usize, limit: usize) -> Result<Value, LocalError> {
    if !(1..=500).contains(&limit) {
        return Err(Invalid("limit must be from 1 to 500"));
    }
    let mut keys = engine.state.current.output_keys().collect::<Vec<_>>();
    keys.sort_unstable();
    let mut outputs = vec![];
    for key in keys.iter().skip(offset).take(limit) {
        let id = engine
            .state
            .current
            .get(key)
            .ok_or(LocalError::InvalidStore)?;
        let formula = engine.get(&formula::definition(key)?)?;
        outputs.push(json!({"key":key,"dirty":engine.state.is_dirty(*id),"formula":formula}));
    }
    Ok(json!({"outputs":outputs,"total":keys.len(),"rules":formula::rules(engine)?}))
}

impl LazyLocalEngine {
    /// A refresh continues past an output with no value, so its result names it.
    fn refreshed(&mut self, report: &Recomputed) -> Result<Value, LocalError> {
        let mut without = Vec::new();
        for key in &report.processed {
            if self.get(key)?.as_ref().and_then(formula::missing).is_some() {
                without.push(key);
            }
        }
        let mut result = json!(report);
        result["without_value"] = json!(without);
        Ok(result)
    }

    fn apply(&mut self, doc: &str, updates: Records, recompute: bool) -> Result<Value, LocalError> {
        if doc.is_empty() {
            return Err(Invalid("empty document"));
        }
        if recompute {
            let report = self.patch_many_and_recompute(doc, updates, formula::calculate)?;
            self.refreshed(&report)
        } else {
            Ok(json!(self.patch_many(doc, updates)?))
        }
    }

    /// Run a named, structured operation. Formulas are data and have no
    /// access to the host file system, the network or a command interpreter.
    ///
    /// A command that saves data removes the secrets from it first. Then `redacted` in the
    /// result is their number.
    pub fn run_command(
        &mut self,
        operation: &str,
        mut arguments: Value,
    ) -> Result<Value, LocalError> {
        if !arguments.is_object() {
            return Err(Invalid("the arguments must be an object"));
        }
        if let Some(value) = self.lock_command(operation, &arguments) {
            return value;
        }
        let redacted = match operation {
            "ingest_document" | "ingest_documents" | "patch" | "patch_many" | "save_note"
            | "add_notes" => redact_json(&mut arguments),
            _ => 0,
        };
        let mut result = self.run_clean(operation, arguments)?;
        // A write can change the source of a note, and a context must not hide such a note.
        if matches!(
            operation,
            "ingest_document"
                | "ingest_documents"
                | "patch"
                | "patch_many"
                | "define"
                | "recompute_dirty"
                | "rollback"
                | "save_note"
                | "forget_note"
                | "list_dirty"
                | "build_context_lock"
        ) {
            // The command is complete, so a fault here must not look like a fault of it.
            if let Ok(stale) = links::stale(|key| self.get(key))
                && !stale.is_empty()
            {
                result["stale_notes"] = json!(stale);
            }
        }
        if redacted > 0 {
            result["redacted"] = json!(redacted);
        }
        Ok(result)
    }

    fn run_clean(&mut self, operation: &str, arguments: Value) -> Result<Value, LocalError> {
        let mut request = json!({"operation":operation});
        request["arguments"] = arguments;
        let command: Command = serde_json::from_value(request)?;
        Ok(match command {
            Command::IngestDocument { document, records } => {
                let records = records.records()?;
                json!(self.load()?.ingest_document(&document, records)?)
            }
            Command::IngestDocuments { documents } => {
                let records = documents
                    .into_iter()
                    .map(|(name, doc)| Ok((name, doc.records()?)))
                    .collect::<Result<_, LocalError>>()?;
                json!(self.load()?.ingest_documents(records)?)
            }
            Command::Patch {
                document,
                record,
                fields,
                recompute,
            } => self.apply(&document, BTreeMap::from([(record, fields)]), recompute)?,
            Command::PatchMany {
                document,
                updates,
                recompute,
            } => self.apply(&document, updates, recompute)?,
            Command::Field {
                document,
                record,
                field,
            } => {
                if document.is_empty() || record.is_empty() || field.is_empty() {
                    return Err(Invalid("empty document, record or field"));
                }
                lookup(self.get(&Key::field(&document, &record, &field))?)
            }
            Command::Keys { document } => {
                if document.is_empty() {
                    return Err(Invalid("empty document"));
                }
                let keys = self.get(&Key::rows(&document))?;
                json!({"found":keys.is_some(),"keys":keys.unwrap_or_else(||json!([]))})
            }
            Command::Define { name, arg, formula } => {
                formula::define(self.load()?, &output(name, arg)?, formula)?
            }
            Command::Get { name, arg } => answer(formula::get(self, &output(name, arg)?)?),
            Command::Manifest { name, arg } => {
                json!({"manifest":self.manifest(&output(name,arg)?)?})
            }
            Command::ListDocuments {} => {
                let mut docs = self.load()?.state.current.documents().collect::<Vec<_>>();
                docs.sort_unstable();
                json!({"documents":docs})
            }
            Command::ListOutputs { offset, limit } => {
                catalog(self.load()?, offset.unwrap_or(0), limit.unwrap_or(50))?
            }
            Command::RecomputeDirty {} => {
                let report = self.load()?.recompute_dirty(formula::calculate)?;
                self.refreshed(&report)?
            }
            Command::ListDirty {} => json!({"dirty":self.load()?.dirty()?}),
            Command::BuildContextLock {} => json!(self.load()?.build_context_lock()?),
            Command::Status {} => {
                json!({"mode":"local","head_generation":self.head_generation(),"is_loaded":self.is_loaded()})
            }
            Command::GraphStats {} => {
                let engine = self.load()?;
                crate::report::stats(engine.graph(), engine.head_generation())
            }
            Command::Generations {} => {
                json!({"head_generation":self.head_generation(),"generations":self.engine.store.generation_ids()?})
            }
            Command::Rollback { target_gen } => {
                self.load()?.rollback(target_gen)?;
                json!({"head_generation":target_gen})
            }
            Command::SaveNote(note) => notes::save(self.load()?, note)?,
            Command::ForgetNote { note } => notes::forget(self.load()?, &note)?,
            Command::Search { query, limit } => {
                super::search::search(self.load()?, &query, limit.unwrap_or(5))?
            }
            Command::AddNotes {
                notes,
                session,
                saved,
            } => notes::add(self.load()?, notes, session.as_deref(), &saved)?,
            Command::Overview {} => notes::overview(self.load()?)?,
        })
    }
}
