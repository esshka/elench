//! The offline server uses the local runtime directly.

use super::{Rpc, prepare_folder, store_error};
use elench_runtime::local::{LazyLocalEngine, LocalEngine, LocalError};
use serde_json::Value;
use std::{io, path::Path};

/// A local store and the catalog of its operations.
pub struct LocalServer {
    engine: LazyLocalEngine,
    definition: Value,
}

impl LocalServer {
    /// Open a local store. Model clients and caches are unnecessary.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::open_with_mode(path, false)
    }

    pub fn open_with_mode(path: impl AsRef<Path>, strict: bool) -> Result<Self, String> {
        let path = path.as_ref();
        prepare_folder(path)?;
        let engine = LocalEngine::open_lazy_with_mode(path, strict).map_err(|e| match e {
            LocalError::Store(error) => store_error(path, &error),
            _ => format!("cannot load the local store: {e}"),
        })?;
        let mut definition: Value =
            serde_json::from_str(include_str!("local.json")).map_err(|e| e.to_string())?;
        if strict {
            definition["tools"]
                .as_array_mut()
                .ok_or("invalid catalog")?
                .extend(elench_runtime::local::portable::lock_tools());
        }
        Ok(Self { engine, definition })
    }

    /// Serve a stream of line-delimited JSON-RPC requests.
    pub fn serve(&mut self, input: impl io::BufRead, output: impl io::Write) -> io::Result<()> {
        Rpc::serve(self, input, output)
    }

    /// Handle one line. Notifications have no response.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        Rpc::handle_line(self, line)
    }
}

impl Rpc for LocalServer {
    fn definition(&self) -> &Value {
        &self.definition
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        if !self.definition["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|t| t["name"] == name))
        {
            return Err(format!("unknown tool: {name}"));
        }
        self.engine
            .run_command(name.trim_start_matches("elench_"), args.clone())
            .map_err(|e| {
                if elench_runtime::local::portable::is_lock_operation(
                    name.trim_start_matches("elench_"),
                ) {
                    elench_runtime::local::portable::error_report(&e).to_string()
                } else {
                    e.to_string()
                }
            })
    }
}
