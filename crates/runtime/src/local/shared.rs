//! One local store for many MCP servers. A command has the file for itself, and then
//! releases it.

use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::{LazyLocalEngine, LocalEngine, LocalError, Value, portable};

const WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

const BUSY: &str = "the store is open in a program that does not share it, for example an \
                    Elench server of version 0.4.3 or earlier, or a Python program. Close \
                    this program, then try again.";

/// A store that is open only during a command. Thus each command reads the last commit,
/// also one of a different process.
// ponytail: a full graph operation loads the graph each time. Keep the last graph and
// compare the head generation if this is too slow for a large memory.
pub struct SharedLocalEngine {
    path: PathBuf,
    strict: bool,
}

fn is_locked(error: &LocalError) -> bool {
    matches!(error, LocalError::Store(error) if error.is_locked())
}

impl SharedLocalEngine {
    /// Makes the store if there is no file. A store that is in use is not an error: the
    /// commands wait for it.
    pub fn open(path: impl AsRef<Path>, strict: bool) -> Result<Self, LocalError> {
        let shared = Self {
            path: path.as_ref().into(),
            strict,
        };
        match shared.engine() {
            Err(error) if !is_locked(&error) => Err(error),
            _ => Ok(shared),
        }
    }

    fn engine(&self) -> Result<LazyLocalEngine, LocalError> {
        LocalEngine::open_lazy_shared(&self.path, self.strict)
    }

    /// `LazyLocalEngine::run_command` on the last state of the store. The error is the text
    /// for the client.
    pub fn run_command(&self, operation: &str, arguments: Value) -> Result<Value, String> {
        let start = Instant::now();
        let opened = loop {
            match self.engine() {
                Err(error) if is_locked(&error) => {
                    if start.elapsed() > WAIT {
                        return Err(BUSY.into());
                    }
                    sleep(Duration::from_millis(10));
                }
                opened => break opened,
            }
        };
        opened
            .and_then(|mut engine| engine.run_command(operation, arguments))
            .map_err(|error| {
                if portable::is_lock_operation(operation) {
                    portable::error_report(&error).to_string()
                } else {
                    error.to_string()
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn two_engines_use_one_store() {
        let dir = tempfile::tempdir().unwrap();
        for strict in [false, true] {
            let path = dir.path().join(format!("{strict}.redb"));
            let a = SharedLocalEngine::open(&path, strict).unwrap();
            let b = SharedLocalEngine::open(&path, strict).unwrap();
            let field = |name| json!({"op":"field","document":"d","record":"A","field":name});
            let rows = json!({"document":"d","records":[{"id":"A","x":2,"y":3}]});
            a.run_command("ingest_document", rows).unwrap();
            let product = json!({"op":"multiply","left":field("x"),"right":field("y")});
            b.run_command("define", json!({"name":"p","formula":product}))
                .unwrap();
            // Each one changes a field after the other one: no change is lost.
            for (engine, fields) in [(&a, json!({"x":5})), (&b, json!({"y":7}))] {
                let patch = json!({"document":"d","record":"A","fields":fields,"recompute":true});
                engine.run_command("patch", patch).unwrap();
            }
            let result = a.run_command("get", json!({"name":"p"})).unwrap();
            assert_eq!(result["value"], 35);
        }
    }

    #[test]
    fn a_program_that_keeps_the_store_gives_a_clear_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.redb");
        let kept = LocalEngine::open_lazy_shared(&path, false).unwrap();
        let shared = SharedLocalEngine::open(&path, false).unwrap();
        assert_eq!(shared.run_command("status", json!({})).unwrap_err(), BUSY);
        drop(kept);
        shared.run_command("status", json!({})).unwrap();
    }
}
