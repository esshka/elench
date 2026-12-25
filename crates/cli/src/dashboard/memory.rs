//! The state of the store file, read again only after the file changed.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use elench_runtime::observe::{Filter, MemoryView};
use elench_store::{StoreError, StoreReader};
use serde_json::{Value, json};

/// The length and the time of the last change.
type Stamp = (u64, Option<SystemTime>);
/// A generation is one state only in one file, so its number is not sufficient: a person can
/// put an old copy of the file back.
type Identity = (u64, [u8; 32]);

struct Head {
    identity: Identity,
    time: i64,
    view: MemoryView,
    overview: Value,
}

#[derive(Default)]
struct Seen {
    stamp: Option<Stamp>,
    /// The last generation that the dashboard could read.
    head: Option<Arc<Head>>,
    status: &'static str,
    message: String,
    /// A new number for each new state, so that the page knows when to draw again.
    version: u64,
}

struct Change {
    parent: Option<u64>,
    value: Value,
}

#[derive(Default)]
struct History {
    /// The newest generation in `changes`.
    newest: Option<Identity>,
    // A generation is immutable, so its change is calculated one time.
    changes: BTreeMap<u64, Change>,
}

pub struct Memory {
    path: PathBuf,
    seen: Mutex<Seen>,
    history: Mutex<History>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn explain(error: &StoreError) -> (&'static str, String) {
    if error.is_locked() {
        let message = "A program has this memory open and does not share it. Update elench-mcp \
                       and start it again, or close the Python program.";
        ("locked", message.into())
    } else {
        (
            "error",
            format!("Cannot read this file as an Elench memory: {error}"),
        )
    }
}

/// redb can panic on a damaged file. The page must tell about it, and not show old data.
fn guard<T>(read: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
    catch_unwind(AssertUnwindSafe(read)).unwrap_or(Err(StoreError::Integrity))
}

impl Memory {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            seen: Mutex::default(),
            history: Mutex::default(),
        }
    }

    /// `None` if there is no file.
    fn stamp(&self) -> Result<Option<Stamp>, StoreError> {
        match std::fs::metadata(&self.path) {
            Ok(file) => Ok(Some((file.len(), file.modified().ok()))),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Reads the head of the store. An API answer in the store changes the file and not the
    /// head: then `known` stays.
    fn load(&self, known: Option<Arc<Head>>) -> Result<Option<Arc<Head>>, StoreError> {
        let reader = StoreReader::open(&self.path)?;
        let Some(head) = reader.head_generation()? else {
            return Ok(None);
        };
        let identity = (head, reader.fingerprint(head)?);
        if known
            .as_ref()
            .is_some_and(|known| known.identity == identity)
        {
            return Ok(known);
        }
        let generation = reader.generation(head)?;
        let view = MemoryView::new(generation.graph);
        Ok(Some(Arc::new(Head {
            identity,
            time: generation.timestamp,
            overview: view.overview(),
            view,
        })))
    }

    fn refresh(&self) -> MutexGuard<'_, Seen> {
        let mut seen = lock(&self.seen);
        // Before the read: a write during the read causes one more read.
        let stamp = self.stamp();
        let is_ready = matches!(seen.status, "ready" | "empty");
        if is_ready && matches!(&stamp, Ok(Some(stamp)) if Some(stamp) == seen.stamp.as_ref()) {
            return seen;
        }
        let known = seen.head.clone();
        let (status, message, head) = match stamp {
            Ok(None) => ("missing", String::new(), None),
            Ok(Some(stamp)) => {
                seen.stamp = Some(stamp);
                match guard(|| self.load(known.clone())) {
                    Ok(Some(head)) => ("ready", String::new(), Some(head)),
                    Ok(None) => ("empty", String::new(), None),
                    Err(error) => {
                        let (status, message) = explain(&error);
                        (status, message, known.clone())
                    }
                }
            }
            Err(error) => {
                let (status, message) = explain(&error);
                (status, message, known.clone())
            }
        };
        let identity = |head: &Option<Arc<Head>>| head.as_ref().map(|head| head.identity);
        if (status, &message) != (seen.status, &seen.message) || identity(&head) != identity(&known)
        {
            seen.version += 1;
        }
        (seen.status, seen.message, seen.head) = (status, message, head);
        seen
    }

    /// The health of the memory. A page that has this version gets only the version.
    pub fn state(&self, version: &str) -> Value {
        let seen = self.refresh();
        // The process ID is different after a restart of the dashboard.
        let current = format!("{}-{}", std::process::id(), seen.version);
        if version == current {
            return json!({ "version": current });
        }
        let path = std::path::absolute(&self.path).unwrap_or_else(|_| self.path.clone());
        let head = seen.head.as_deref();
        json!({
            "version": current,
            "status": seen.status,
            "message": seen.message,
            "store": path.display().to_string(),
            "generation": head.map(|head| head.identity.0),
            "time": head.filter(|head| !head.view.is_local()).map(|head| head.time),
            "overview": head.map(|head| &head.overview),
        })
    }

    fn head(&self) -> Result<Arc<Head>, String> {
        let seen = self.refresh();
        let message = if seen.message.is_empty() {
            "this memory is empty"
        } else {
            &seen.message
        };
        seen.head.clone().ok_or(message.into())
    }

    pub fn items(&self, filter: Filter<'_>, limit: usize) -> Result<Value, String> {
        Ok(self.head()?.view.items(filter, limit))
    }

    pub fn item(&self, id: &str) -> Result<Value, String> {
        let gone = || format!("no item {id} in the current generation");
        let node = id.parse().map_err(|_| gone())?;
        self.head()?.view.item(node).ok_or_else(gone)
    }

    /// The generations before `before`, the newest first.
    pub fn history(&self, before: Option<u64>, limit: usize) -> Result<Value, String> {
        let mut history = lock(&self.history);
        guard(|| self.pages(&mut history, before, limit)).map_err(|error| explain(&error).1)
    }

    fn pages(
        &self,
        history: &mut History,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Value, StoreError> {
        let reader = StoreReader::open(&self.path)?;
        let head = reader.head_generation()?.unwrap_or(0);
        let mut ids = reader.generation_ids()?;
        if let Some((newest, print)) = history.newest
            && (ids.binary_search(&newest).is_err() || reader.fingerprint(newest)? != print)
        {
            *history = History::default();
        }
        ids.retain(|&id| before.is_none_or(|before| id < before));
        let is_more = ids.len() > limit;
        ids.drain(..ids.len().saturating_sub(limit));

        // The parent of a generation is usually the next one in the list.
        let mut next: Option<(u64, Option<u64>, i64, MemoryView)> = None;
        for &id in ids.iter().rev() {
            if history.changes.contains_key(&id) {
                continue;
            }
            let load = |id| {
                reader.generation(id).map(|generation| {
                    let (parent, time) = (generation.parent, generation.timestamp);
                    (id, parent, time, MemoryView::new(generation.graph))
                })
            };
            let (_, parent, time, view) = match next.take() {
                Some(loaded) if loaded.0 == id => loaded,
                _ => load(id)?,
            };
            next = parent.map(load).transpose()?;
            let value = json!({
                "generation": id,
                "time": (!view.is_local()).then_some(time),
                "events": view.change(next.as_ref().map(|(.., view)| view)),
            });
            history.changes.insert(id, Change { parent, value });
            if history.newest.is_none_or(|(newest, _)| newest < id) {
                history.newest = Some((id, reader.fingerprint(id)?));
            }
        }

        let mut line = BTreeSet::new();
        let mut next = Some(head);
        while let Some(id) = next {
            line.insert(id);
            next = history.changes.get(&id).and_then(|change| change.parent);
        }
        let known = line.first().copied().unwrap_or(0);
        let entries: Vec<Value> = ids
            .iter()
            .rev()
            .filter_map(|id| {
                let mut value = history.changes.get(id)?.value.clone();
                value["is_head"] = json!(*id == head);
                // A rollback moved the head to a different line.
                value["is_undone"] = json!(*id > known && !line.contains(id));
                Some(value)
            })
            .collect();
        Ok(json!({ "entries": entries, "more": is_more }))
    }
}
