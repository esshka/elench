//! A JSON-RPC session with the server in memory, for the test files. The oracles are
//! mocks: no test makes a network call.

#![allow(dead_code, reason = "each test file uses a part of this module")]
#![allow(
    clippy::needless_pass_by_value,
    reason = "a call site gives a `json!` value"
)]

use elench_mcp::{McpServer, open_store};
use elench_runtime::mock::{MockSystem1, MockSystem2};
use elench_runtime::{Bm25Retriever, EdgeClass, Engine, EngineConfig};
use serde_json::{Value, json};
use tempfile::TempDir;

pub const PARIS: &str = "The office is in Paris.";
pub const BERLIN: &str = "The office moved to Berlin.";
pub const PLAN: &str = "Book a train to Paris for the team.";
pub const PLAN_NEW: &str = "Book a train to Berlin for the team.";
pub const QUESTION: &str = "Where is the office?";
pub const CLOCK: i64 = 1000;

pub struct Session {
    pub server: McpServer<MockSystem1, MockSystem2, Bm25Retriever>,
    next_id: u64,
    // The store file is in this folder.
    _folder: TempDir,
}

impl Session {
    pub fn new(system1: MockSystem1, system2: MockSystem2) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = open_store(&folder.path().join("elench.redb")).unwrap();
        let retriever = Bm25Retriever::default();
        let engine =
            Engine::open(store, system1, system2, retriever, EngineConfig::default()).unwrap();
        Self {
            server: McpServer::new(engine, None, || CLOCK).unwrap(),
            next_id: 0,
            _folder: folder,
        }
    }

    /// Berlin supersedes Paris, and a rebuild of the plan gives the Berlin plan.
    pub fn office() -> Self {
        Self::new(
            MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes),
            MockSystem2::default().rewrite(PLAN, PLAN_NEW),
        )
    }

    pub fn send(&mut self, message: &Value) -> Value {
        let answer = self.server.handle_line(&message.to_string()).unwrap();
        serde_json::from_str(&answer).unwrap()
    }

    /// The full answer to a request.
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let answer =
            self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        assert_eq!(answer["jsonrpc"], "2.0");
        assert_eq!(answer["id"], id);
        answer
    }

    pub fn result(&mut self, method: &str, params: Value) -> Value {
        let answer = self.request(method, params);
        assert!(answer.get("error").is_none(), "{method}: {answer}");
        answer["result"].clone()
    }

    pub fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.result(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
    }

    /// The structured result of a tool call with no error.
    pub fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let result = self.call(name, arguments);
        assert_eq!(result["isError"], false, "{name}: {result}");
        let content = result["content"].as_array().unwrap();
        assert_eq!((content.len(), &content[0]["type"]), (1, &json!("text")));
        let text: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, result["structuredContent"]);
        assert!(text.is_object(), "{name} gives an object");
        text
    }

    /// The text of a tool call that gives an error.
    pub fn tool_error(&mut self, name: &str, arguments: Value) -> String {
        let result = self.call(name, arguments);
        assert_eq!(result["isError"], true, "{name}: {result}");
        assert!(result.get("structuredContent").is_none());
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    /// Paris, a plan made from Paris, then Berlin: the ids of the three.
    pub fn stale_plan(&mut self) -> (String, String, Value) {
        let paris = self.tool(
            "elench_ingest_fact",
            json!({ "text": PARIS, "source": "user", "event_time": 1 }),
        );
        let paris = paris["id"].as_str().unwrap().to_string();
        let plan = self.tool(
            "elench_add_derived",
            json!({ "text": PLAN, "manifest_ids": [paris], "event_time": 2, "gen_time": 2 }),
        );
        assert_eq!(plan["generation"], 2);
        let berlin = self.tool(
            "elench_ingest_fact",
            json!({ "text": BERLIN, "source": "user", "event_time": 3 }),
        );
        (paris, plan["id"].as_str().unwrap().to_string(), berlin)
    }

    pub fn lock(&mut self, query: &str) -> Value {
        self.tool(
            "elench_build_context_lock",
            json!({ "compact_state": "state", "query": query }),
        )
    }
}

pub fn texts(lock: &Value) -> Vec<&str> {
    let mut texts: Vec<&str> = lock["active_nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["text"].as_str().unwrap())
        .collect();
    texts.sort_unstable();
    texts
}

pub fn names(list: &Value, key: &str) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| item[key].as_str().unwrap().to_string())
        .collect()
}
