//! A Model Context Protocol (MCP) server for the Elench engine: JSON-RPC 2.0 messages,
//! one on each line. The Python server (`crates/py-bridge/tools/elench_mcp.py`) gives
//! the same tools, resources and answers.

pub mod config;
mod local;
pub use local::LocalServer;
mod schema;
mod tools;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use elench_core::NodeId;
use elench_runtime::{CandidateRetriever, Engine, System1Oracle, System2Oracle};
use elench_store::Store;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

/// The version of the protocol that this server speaks. A client that asks for a
/// different version gets this one.
pub const PROTOCOL_VERSION: &str = "2025-03-26";

// The tools and the resources. The Python server has a copy, and a Python test compares
// the two.
const DEFINITION: &str = include_str!("tools.json");

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const UNKNOWN_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNKNOWN_RESOURCE: i64 = -32002;

/// A fault of a request: the JSON-RPC error code and its text.
type Fault = (i64, String);

pub struct McpServer<S1, S2, R> {
    engine: Engine<S1, S2, R>,
    /// The file with the answers of the model calls, if it is not the engine store.
    cache: Option<Arc<Store>>,
    runtime: Runtime,
    clock: Box<dyn Fn() -> i64>,
    definition: Value,
    /// The items that each open task read. They are in memory only: after a restart, a
    /// call with an old task gives an error, and not a conclusion with lost sources.
    tasks: BTreeMap<String, BTreeSet<NodeId>>,
}

impl<S1, S2, R> McpServer<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// `clock` gives the Unix seconds for a call that gives no time.
    pub fn new(
        engine: Engine<S1, S2, R>,
        cache: Option<Arc<Store>>,
        clock: impl Fn() -> i64 + 'static,
    ) -> io::Result<Self> {
        // One worker drives the HTTP connections between two calls. A current-thread
        // runtime drives nothing between two `block_on` calls.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        Ok(Self {
            engine,
            cache,
            runtime,
            clock: Box::new(clock),
            definition: serde_json::from_str(DEFINITION).map_err(io::Error::other)?,
            tasks: BTreeMap::new(),
        })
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

impl<S1: System1Oracle, S2: System2Oracle, R: CandidateRetriever> Rpc for McpServer<S1, S2, R> {
    fn definition(&self) -> &Value {
        &self.definition
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        McpServer::call_tool(self, name, args)
    }
}

trait Rpc {
    fn definition(&self) -> &Value;
    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, String>;

    /// Reads one message from each line of `input` and writes each answer as one line
    /// to `output`, until `input` ends.
    fn serve(&mut self, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
        let mut bytes = Vec::new();
        while input.read_until(b'\n', &mut bytes)? > 0 {
            // A line that is not UTF-8 gets a parse error. It must not stop the server.
            let line = String::from_utf8_lossy(&bytes);
            if !line.trim().is_empty()
                && let Some(answer) = self.handle_line(&line)
            {
                writeln!(output, "{answer}")?;
                output.flush()?;
            }
            bytes.clear();
        }
        Ok(())
    }

    /// The answer to one line, or `None` for a notification.
    fn handle_line(&mut self, line: &str) -> Option<String> {
        let answer = match serde_json::from_str::<Value>(line) {
            Err(_) => Some(failure(
                &Value::Null,
                (PARSE_ERROR, "the message is not correct JSON".into()),
            )),
            Ok(Value::Array(batch)) if !batch.is_empty() => {
                let answers: Vec<Value> = batch
                    .iter()
                    .filter_map(|message| self.message(message))
                    .collect();
                (!answers.is_empty()).then_some(Value::Array(answers))
            }
            Ok(message) => self.message(&message),
        };
        answer.map(|answer| answer.to_string())
    }

    fn message(&mut self, message: &Value) -> Option<Value> {
        let id = message.get("id");
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // This server sends no request, so an answer from the client has no use.
            let is_answer = message.get("result").is_some() || message.get("error").is_some();
            let fault = (
                INVALID_REQUEST,
                "the message is not a JSON-RPC request".into(),
            );
            return (!is_answer).then(|| failure(id.unwrap_or(&Value::Null), fault));
        };
        // A message with no id is a notification: it gets no answer.
        let id = id?;
        let params = message.get("params").unwrap_or(&Value::Null);
        Some(match self.request(method, params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(fault) => failure(id, fault),
        })
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, Fault> {
        match method {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {}, "resources": {} },
                "serverInfo": { "name": "elench", "version": env!("CARGO_PKG_VERSION") },
                "instructions": self.definition()["instructions"],
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.definition()["tools"] })),
            "tools/call" => {
                let name = text_param(params, "name")?;
                let arguments = match params.get("arguments") {
                    None | Some(Value::Null) => &json!({}),
                    Some(arguments) => arguments,
                };
                Ok(match self.call_tool(name, arguments) {
                    Ok(result) => json!({
                        "content": [{ "type": "text", "text": result.to_string() }],
                        "structuredContent": result,
                        "isError": false,
                    }),
                    Err(message) => json!({
                        "content": [{ "type": "text", "text": message }],
                        "isError": true,
                    }),
                })
            }
            "resources/list" => Ok(json!({ "resources": self.definition()["resources"] })),
            "resources/read" => {
                let uri = text_param(params, "uri")?;
                if !self.definition()["resources"]
                    .as_array()
                    .is_some_and(|resources| resources.iter().any(|r| r["uri"] == uri))
                {
                    return Err((UNKNOWN_RESOURCE, format!("unknown resource: {uri}")));
                }
                let tool = match uri {
                    "elench://graph/stats" => "elench_graph_stats",
                    "elench://local/status" => "elench_status",
                    "elench://rules" => "elench_rules",
                    "elench://graph/dirty" => "elench_list_dirty",
                    _ => return Err((UNKNOWN_RESOURCE, format!("unknown resource: {uri}"))),
                };
                let text = self
                    .call_tool(tool, &json!({}))
                    .map_err(|message| (INVALID_PARAMS, message))?
                    .to_string();
                Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }],
                }))
            }
            _ => Err((UNKNOWN_METHOD, format!("unknown method: {method}"))),
        }
    }
}

fn text_param<'a>(params: &'a Value, name: &str) -> Result<&'a str, Fault> {
    params
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| (INVALID_PARAMS, format!("`{name}` must be a string")))
}

fn failure(id: &Value, (code, message): Fault) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Opens a store file, and makes its folder if necessary. The text of an error says
/// what to do if a different process has the file.
pub fn open_store(path: &Path) -> Result<Arc<Store>, String> {
    prepare_folder(path)?;
    Store::open_shared(path, false)
        .map(Arc::new)
        .map_err(|error| store_error(path, &error))
}

fn prepare_folder(path: &Path) -> Result<(), String> {
    // The folder of a new store does not always exist.
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("cannot open the store `{}`: {error}", path.display()))?;
    }
    Ok(())
}

fn store_error(path: &Path, error: &elench_store::StoreError) -> String {
    if error.is_locked() {
        format!(
            "the store `{}` is open in a different process. One process can have a \
                 store file open at a time. Stop the other process (a second MCP server, a \
                 Python engine or a benchmark), or give a different file with --store.",
            path.display()
        )
    } else {
        format!("cannot open the store `{}`: {error}", path.display())
    }
}
