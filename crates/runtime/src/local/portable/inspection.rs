//! Shared inspection for verified locks and store-scoped protocol operations.
use super::{
    BTreeMap, BTreeSet, Key, LazyLocalEngine, LocalError, Result, SharedLocks, VerifiedContext,
    formula,
};
use LocalError::Invalid;
use elench_store::StoreError;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;

#[must_use]
pub fn status(error: &LocalError) -> &'static str {
    match error {
        LocalError::Store(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            "incomplete"
        }
        Invalid(
            "unsupported callback rebuild"
            | "unsupported retrieval rebuild"
            | "unsupported scope"
            | "decision package has no full rebuild evidence"
            | "strict mode required",
        )
        | LocalError::Definitions => "unsupported",
        LocalError::Dirty
        | LocalError::StaleBatch
        | Invalid(
            "rebuild mismatch" | "unknown selection" | "ranking mismatch" | "selection mismatch"
            | "renderer mismatch",
        ) => "mismatch",
        _ => "invalid",
    }
}

/// Never echo serialized inputs, file names or provider messages.
#[must_use]
pub fn error_report(error: &LocalError) -> Value {
    let message = match error {
        Invalid(text) => *text,
        LocalError::Definitions => "unresolved definitions",
        LocalError::Dirty => "the output needs recompute",
        LocalError::Json(_) => "invalid JSON or arguments",
        _ => "cannot complete the lock operation",
    };
    json!({"status":status(error),"error":message})
}

impl VerifiedContext {
    #[must_use]
    pub fn report(&self) -> Value {
        json!({"status":"pass","id":self.manifest.id(),"outputs":self.outputs(),
            "nodes":self.manifest.nodes(),"objects":self.manifest.objects()})
    }

    /// Export counts only. This identity describes a summary, never the original context.
    #[must_use]
    pub fn redact(&self) -> Value {
        metadata(
            "local",
            self.manifest.nodes(),
            self.manifest.body.selected.len(),
        )
    }

    pub fn current_report(&self, engine: &mut LazyLocalEngine) -> Result<Value> {
        let diff = self.check_current_lazy(engine)?;
        let current = diff.current();
        Ok(
            json!({"status":if current{"pass"}else{"mismatch"},"id":self.manifest.id(),"current":current,"diff":diff}),
        )
    }

    /// Report recorded reads. With a baseline, follow the first changed
    /// dependency in topological order to the requested output.
    pub fn why(&self, key: &Key, before: Option<&Self>) -> Result<Value> {
        let target = self
            .rows
            .iter()
            .position(|r| &r.payload.key == key && formula::visible(key))
            .ok_or(Invalid("unknown selection"))?;
        let row = &self.rows[target];
        let direct: Vec<_> = row
            .inputs
            .iter()
            .map(|&i| &self.rows[i].payload.key)
            .filter(|k| formula::visible(k))
            .collect();
        let mut parent = BTreeMap::new();
        let mut queue = VecDeque::from([target]);
        while let Some(i) = queue.pop_front() {
            for &j in &self.rows[i].inputs {
                if let std::collections::btree_map::Entry::Vacant(slot) = parent.entry(j) {
                    slot.insert(i);
                    queue.push_back(j);
                }
            }
        }
        let mut path = Vec::new();
        let mut reason = None;
        if let Some(old) = before {
            let delta = old.diff(self);
            let changes: BTreeMap<_, _> = delta
                .changes
                .iter()
                .rev()
                .map(|c| (&c.key, c.reason))
                .collect();
            for mut i in parent.keys().copied().chain([target]) {
                if let Some(change) = changes.get(&self.rows[i].payload.key) {
                    reason = Some(*change);
                    loop {
                        path.push(&self.rows[i].payload.key);
                        if i == target {
                            break;
                        }
                        i = parent[&i];
                    }
                    break;
                }
            }
        }
        Ok(
            json!({"id":self.manifest.id(),"key":key,"node":row.id.to_string(),
            "definition":row.spec.map(|id|id.to_string()),"record":row.record.map(|id|id.to_string()),
            "direct_reads":direct,"before":before.map(|b|b.manifest.id()),"reason":reason,"path":path}),
        )
    }
}

pub(crate) fn metadata(kind: &str, nodes: usize, selected: usize) -> Value {
    let mut summary = json!({"format":"elench.summary.v1","scope":"metadata","kind":kind,
        "nodes":nodes,"selected":selected,"replayable":false});
    summary["id"] = json!(
        blake3::hash(summary.to_string().as_bytes())
            .to_hex()
            .to_string()
    );
    summary
}

impl LazyLocalEngine {
    /// A dirty frontier is observable. A specific initiating edit may no longer be known.
    pub fn why_dirty(&mut self, key: &Key) -> Result<Value> {
        let db = self.load()?;
        let dirty: BTreeSet<_> = db.dirty()?.into_iter().collect();
        let mut current = key.clone();
        let mut path = vec![current.clone()];
        let is_dirty = dirty.contains(key);
        let mut inputs = db.manifest(key)?;
        if is_dirty {
            while let Some(next) = inputs.iter().find(|k| dirty.contains(k)) {
                current = next.clone();
                path.push(current.clone());
                inputs = db.manifest(&current)?;
            }
        }
        path.reverse();
        Ok(json!({"dirty":is_dirty,"key":key,"path":path,"frontier_reads":inputs}))
    }
}

const PAGE: usize = 16_384;

fn page(text: &str, offset: usize, limit: usize) -> Result<Value> {
    if !(4..=PAGE).contains(&limit) || !text.is_char_boundary(offset) {
        return Err(Invalid("invalid page"));
    }
    let mut end = text.len().min(offset.saturating_add(limit));
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(
        json!({"text":&text[offset..end],"offset":offset,"next":(end < text.len()).then_some(end),
        "bytes":text.len()}),
    )
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    CaptureContext {
        keys: Option<Vec<Key>>,
        scope: Option<String>,
    },
    VerifyLock {
        id: String,
    },
    DiffLocks {
        before: String,
        after: String,
    },
    CheckCurrent {
        id: String,
    },
    Why {
        id: String,
        name: String,
        arg: Option<String>,
        before: Option<String>,
    },
    WhyDirty {
        name: String,
        arg: Option<String>,
    },
    RedactLock {
        id: String,
    },
    ReplayLock {
        id: String,
    },
    RebuildLock {
        id: String,
        scope: String,
    },
}

fn read(archive: &SharedLocks, id: &str) -> Result<VerifiedContext> {
    if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Invalid("invalid lock ID"));
    }
    archive.read(id)
}

#[must_use]
pub fn is_lock_operation(op: &str) -> bool {
    matches!(
        op,
        "capture_context"
            | "verify_lock"
            | "diff_locks"
            | "check_current"
            | "why"
            | "why_dirty"
            | "redact_lock"
            | "replay_lock"
            | "rebuild_lock"
    )
}

impl LazyLocalEngine {
    pub(crate) fn lock_command(&mut self, op: &str, args: &Value) -> Option<Result<Value>> {
        if !is_lock_operation(op) {
            return None;
        }
        Some(self.scoped(op, args.clone()))
    }

    fn scoped(&mut self, op: &str, mut args: Value) -> Result<Value> {
        if !self.engine.store.is_strict() {
            return Err(Invalid("strict mode required"));
        }
        let fields = args.as_object_mut().ok_or(Invalid("invalid arguments"))?;
        if fields.get("scope").is_some_and(Value::is_null) {
            return Err(Invalid("unsupported scope"));
        }
        if let Some(keys) = fields.get("keys") {
            let keys = keys.as_array().ok_or(Invalid("invalid selection"))?;
            if keys.is_empty() || keys.len() > 256 {
                return Err(Invalid("invalid selection"));
            }
            for raw in keys {
                let key: Key = serde_json::from_value(raw.clone())?;
                let canonical = serde_json::to_value(&key)?;
                if !formula::visible(&key)
                    || raw
                        .as_object()
                        .is_none_or(|map| map.keys().any(|field| canonical.get(field).is_none()))
                {
                    return Err(Invalid("invalid selection"));
                }
            }
        }
        if fields.insert("operation".into(), json!(op)).is_some() {
            return Err(Invalid("unexpected operation"));
        }
        let offset = fields
            .remove("offset")
            .map(serde_json::from_value)
            .transpose()?;
        let limit = fields
            .remove("limit")
            .map(serde_json::from_value)
            .transpose()?;
        let request: Request = serde_json::from_value(args)?;
        let mut archive = SharedLocks::in_store(self)?;
        let report = match request {
            Request::CaptureContext { keys, scope } => {
                if offset.is_some() || limit.is_some() {
                    return Err(Invalid("cannot page a capture"));
                }
                if scope.as_deref().is_some_and(|s| s != "local") {
                    return Err(Invalid("unsupported scope"));
                }
                let (lock, _) = archive.save(self, keys.as_deref())?;
                return Ok(
                    json!({"status":"pass","scope":"local","id":lock.id(),"nodes":lock.nodes(),"objects":lock.objects()}),
                );
            }
            Request::VerifyLock { id } => read(&archive, &id)?.report(),
            Request::RedactLock { id } => read(&archive, &id)?.redact(),
            Request::DiffLocks { before, after } => {
                json!(read(&archive, &before)?.diff(&read(&archive, &after)?))
            }
            Request::CheckCurrent { id } => read(&archive, &id)?.current_report(self)?,
            Request::Why {
                id,
                name,
                arg,
                before,
            } => read(&archive, &id)?.why(
                &Key::output(&name, arg.as_deref()),
                before
                    .as_deref()
                    .map(|ref_id| read(&archive, ref_id))
                    .transpose()?
                    .as_ref(),
            )?,
            Request::WhyDirty { name, arg } => {
                self.why_dirty(&Key::output(&name, arg.as_deref()))?
            }
            Request::ReplayLock { id } => {
                let lock = read(&archive, &id)?;
                return page(
                    std::str::from_utf8(lock.rendered()).map_err(|_| super::INVALID)?,
                    offset.unwrap_or(0),
                    limit.unwrap_or(PAGE),
                );
            }
            Request::RebuildLock { id, scope } => {
                if scope != "local" {
                    return Err(Invalid("unsupported scope"));
                }
                let bytes = read(&archive, &id)?.rebuild()?;
                return page(
                    std::str::from_utf8(&bytes).map_err(|_| super::INVALID)?,
                    offset.unwrap_or(0),
                    limit.unwrap_or(PAGE),
                );
            }
        };
        let text = report.to_string();
        if text.len() > PAGE || offset.is_some() || limit.is_some() {
            page(&text, offset.unwrap_or(0), limit.unwrap_or(PAGE))
        } else {
            Ok(report)
        }
    }
}

/// Both strict MCP implementations advertise the same schemas.
#[must_use]
pub fn lock_tools() -> Vec<Value> {
    let id = json!({"type":"string","pattern":"^[a-f0-9]{64}$"});
    let output = json!({"name":{"type":"string"},"arg":{"type":"string"}});
    let scope = json!({"type":"string","enum":["local"]});
    [
        ("capture_context","Save a private local selection in this strict store.",json!({"scope":scope,"keys":{"type":"array","maxItems":256,"items":{"type":"object"}}}),json!([])),
        ("verify_lock","Verify a saved selection.",json!({"id":id}),json!(["id"])),
        ("diff_locks","Compare two local selections.",json!({"before":id,"after":id}),json!(["before","after"])),
        ("check_current","Compare a saved selection with the current generation.",json!({"id":id}),json!(["id"])),
        ("why","Read direct inputs and the first changed path from a prior lock.",json!({"id":id,"name":output["name"],"arg":output["arg"],"before":id}),json!(["id","name"])),
        ("why_dirty","Follow a dirty output to its first dirty dependency.",output,json!(["name"])),
        ("redact_lock","Return a counts-only summary without replay data.",json!({"id":id}),json!(["id"])),
        ("replay_lock","Read verified UTF-8 bytes. Continue at next until null.",json!({"id":id}),json!(["id"])),
        ("rebuild_lock","Rebuild saved formulas and return UTF-8 pages.",json!({"id":id,"scope":scope}),json!(["id","scope"])),
    ].into_iter().map(|(name,description,mut properties,required)|{
        if name!="capture_context" {
            properties["offset"]=json!({"type":"integer","minimum":0});
            properties["limit"]=json!({"type":"integer","minimum":4,"maximum":PAGE});
        }
        json!({"name":format!("elench_{name}"),"description":description,"inputSchema":{
            "type":"object","properties":properties,"required":required,"additionalProperties":false}})
    }).collect()
}
