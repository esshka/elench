//! The tools. Each one gives the JSON value of `elench_runtime::report` for its engine
//! call, as the Python module does.

use std::collections::BTreeSet;
use std::fmt::Display;

use elench_core::{GraphError, NodeId};
use elench_runtime::{CandidateRetriever, NewFact, System1Oracle, System2Oracle, report};
use serde_json::{Value, json};

use crate::{McpServer, schema};

fn text(error: impl Display) -> String {
    error.to_string()
}

// The arguments are checked against the schema before these functions read them, so a
// field that is there has the correct type.

fn string(arguments: &Value, key: &str) -> String {
    arguments[key].as_str().unwrap_or_default().to_string()
}

fn integer(arguments: &Value, key: &str) -> Option<i64> {
    arguments[key].as_i64()
}

fn count(arguments: &Value, key: &str) -> Option<usize> {
    integer(arguments, key).map(|value| usize::try_from(value).unwrap_or(usize::MAX))
}

fn node_id(id: &Value) -> Result<NodeId, String> {
    let id = id.as_str().unwrap_or_default();
    id.parse().map_err(|_| format!("`{id}` is not a node id"))
}

fn node_ids(ids: &Value) -> Result<Vec<NodeId>, String> {
    ids.as_array().into_iter().flatten().map(node_id).collect()
}

fn list<'a>(result: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    result[key].as_array().into_iter().flatten()
}

/// The items that a result shows to the agent. A rule tells how to work, not what is
/// true, so it is not a source. An item that a newer item replaced before the call is
/// history: the result says so.
fn shown(name: &str, result: &Value) -> Result<Vec<NodeId>, String> {
    let items: Vec<&Value> = match name {
        "elench_ingest_fact" | "elench_get_node" => vec![result],
        "elench_ingest_batch" => list(result, "facts").collect(),
        "elench_build_context_lock" => list(result, "active_nodes").collect(),
        "elench_search" => list(result, "items").collect(),
        "elench_list_nodes" => list(result, "nodes").collect(),
        _ => Vec::new(),
    };
    // Only the ingest tools: a new fact can be the old value of a fact in the graph.
    let replaced: Vec<&Value> = items
        .iter()
        .filter(|_| name.starts_with("elench_ingest"))
        .flat_map(|item| list(item, "edges"))
        .filter(|edge| edge["kind"] == "supersedes")
        .map(|edge| &edge["to"])
        .collect();
    items
        .into_iter()
        .filter(|item| item["kind"] != "rule" && item["superseded"] != true)
        .filter(|item| !replaced.contains(&&item["id"]))
        .map(|item| node_id(&item["id"]))
        .collect()
}

fn fact(spec: &Value, now: i64) -> NewFact {
    NewFact {
        text: string(spec, "text"),
        source: string(spec, "source"),
        timestamp: integer(spec, "event_time").unwrap_or(now),
        trust: spec["trust"].as_f64().unwrap_or(1.0),
        relate: spec["relate"].as_bool().unwrap_or(true),
    }
}

impl<S1, S2, R> McpServer<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// The result of a tool, or the text of an error for the caller.
    pub(crate) fn call_tool(&mut self, name: &str, arguments: &Value) -> Result<Value, String> {
        let tool = self.definition["tools"]
            .as_array()
            .and_then(|tools| tools.iter().find(|tool| tool["name"] == name))
            .ok_or_else(|| format!("unknown tool: {name}"))?;
        schema::check(&tool["inputSchema"], arguments, "")?;

        let task = arguments["task"].as_str();
        if name == "elench_begin_task" {
            let task = string(arguments, "task");
            if self.tasks.contains_key(&task) {
                return Err(format!("the task `{task}` is already open"));
            }
            self.tasks.insert(task.clone(), BTreeSet::new());
            return Ok(json!({ "task": task }));
        }
        // Before the call: a call that writes must not write and then give an error.
        if let Some(task) = task.filter(|task| !self.tasks.contains_key(*task)) {
            return Err(format!(
                "the task `{task}` is not open: call `elench_begin_task`, then read its items again"
            ));
        }
        let result = self.run_tool(name, arguments)?;
        if let Some(read) = task.and_then(|task| self.tasks.get_mut(task)) {
            read.extend(shown(name, &result)?);
        }
        if name == "elench_rollback" {
            // An item that a task read can be out of the graph now.
            self.tasks.clear();
        }
        Ok(result)
    }

    fn add_derived(&mut self, arguments: &Value, now: i64, gen_time: i64) -> Result<Value, String> {
        let task = arguments["task"].as_str();
        if task.is_none() && arguments["manifest_ids"].is_null() {
            return Err("`manifest_ids` is necessary if you give no `task`".into());
        }
        let given = node_ids(&arguments["manifest_ids"])?;
        let cited = node_ids(&arguments["cited_ids"])?;
        let event_time = integer(arguments, "event_time").unwrap_or(now);
        let conclusion = string(arguments, "text");
        if task.is_none() && cited.is_empty() {
            let added = self
                .engine
                .add_derived(&conclusion, &given, event_time, gen_time);
            let (id, generation) = added.map_err(text)?;
            return Ok(report::added(id, generation));
        }
        let journal = task.and_then(|task| self.tasks.get_mut(task));
        let mut read = journal.as_deref().cloned().unwrap_or_default();
        read.extend(given.iter().chain(&cited));
        let all: Vec<NodeId> = read.iter().copied().collect();
        let (id, generation) = self
            .engine
            .add_conclusion(&conclusion, &all, &cited, event_time, gen_time)
            .map_err(text)?;
        // The next conclusion of the task knows these items too.
        if let Some(journal) = journal {
            *journal = read;
        }
        Ok(report::conclusion(self.engine.graph(), id, generation))
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> Result<Value, String> {
        // One time for a call: each default of the call is the same second.
        let now = (self.clock)();
        let gen_time = integer(arguments, "gen_time").unwrap_or(now);
        let engine = &mut self.engine;
        Ok(match name {
            "elench_ingest_fact" => {
                let facts = [fact(arguments, now)];
                let result = self.runtime.block_on(engine.ingest_batch(&facts, gen_time));
                report::ingest_one(&result.map_err(text)?)
            }
            "elench_ingest_batch" => {
                let facts: Vec<NewFact> = arguments["facts"]
                    .as_array()
                    .map(|facts| facts.iter().map(|spec| fact(spec, now)).collect())
                    .unwrap_or_default();
                let result = self.runtime.block_on(engine.ingest_batch(&facts, gen_time));
                report::ingest_batch(&result.map_err(text)?)
            }
            "elench_add_derived" => return self.add_derived(arguments, now, gen_time),
            "elench_recompute_dirty" => {
                // An empty list is not the same as no list: it rebuilds nothing.
                let result = if arguments["ids"].is_null() {
                    self.runtime.block_on(engine.recompute(gen_time))
                } else {
                    let ids = node_ids(&arguments["ids"])?;
                    self.runtime.block_on(engine.recompute_only(&ids, gen_time))
                };
                report::rebuild(&result.map_err(text)?, engine.graph())
            }
            "elench_build_context_lock" => {
                let query = string(arguments, "query");
                let lock = self.runtime.block_on(engine.build_context_lock(
                    &string(arguments, "compact_state"),
                    &query,
                    count(arguments, "max_tokens"),
                    integer(arguments, "now").unwrap_or(now),
                ));
                let depth = count(arguments, "history_depth").unwrap_or(1);
                let lock = lock.map_err(text)?;
                let stale = self.runtime.block_on(engine.stale_matches(&query));
                report::context(&lock, &stale.map_err(text)?, engine.graph(), depth)
            }
            "elench_search" => {
                let limit = count(arguments, "limit").unwrap_or(15);
                let query = string(arguments, "query");
                let found = self.runtime.block_on(engine.search(&query, limit));
                report::search(&found.map_err(text)?, engine.graph())
            }
            "elench_add_rule" => {
                let rule = string(arguments, "text");
                // The estimate of the engine: four characters for each token.
                let token_cost =
                    count(arguments, "token_cost").unwrap_or(rule.chars().count().div_ceil(4));
                let (id, generation) =
                    engine.add_rule(&rule, token_cost, gen_time).map_err(text)?;
                report::added(id, generation)
            }
            "elench_rules" => {
                json!({ "rules": report::rules(engine.graph(), engine.config().ucb_beta) })
            }
            "elench_prune_rules" => {
                let max_rules = count(arguments, "max_rules").unwrap_or(0);
                let min_trials = integer(arguments, "min_trials").unwrap_or(0);
                let min_trials = u32::try_from(min_trials).unwrap_or(u32::MAX);
                let result = engine.retire_lowest_lcb_rules(max_rules, min_trials, gen_time);
                report::prune(&result.map_err(text)?)
            }
            "elench_rollback" => {
                let target = integer(arguments, "target_gen").unwrap_or(0).unsigned_abs();
                engine.rollback(target).map_err(text)?;
                json!({ "head_generation": target })
            }
            "elench_graph_stats" => {
                let head = engine.store().head_generation().map_err(text)?;
                report::stats(engine.graph(), head)
            }
            "elench_cache_stats" => {
                let store = self.cache.as_deref().unwrap_or(engine.store());
                report::cache(store.cache_stats())
            }
            "elench_list_dirty" => json!({ "dirty": report::dirty(engine.graph()) }),
            "elench_get_node" => {
                let id = node_id(&arguments["node_id"])?;
                let depth = count(arguments, "history_depth").unwrap_or(1);
                report::node(engine.graph(), id, depth, engine.config().ucb_beta)
                    .ok_or_else(|| text(GraphError::UnknownNode(id)))?
            }
            "elench_list_nodes" => {
                let kind = arguments["kind"].as_str();
                let superseded = arguments["include_superseded"].as_bool().unwrap_or(false);
                let limit = count(arguments, "limit").unwrap_or(50);
                json!({ "nodes": report::nodes(engine.graph(), kind, superseded, limit)? })
            }
            // A tool of `tools.json` that has no arm here is a fault of this file.
            _ => return Err(format!("this server has no code for the tool {name}")),
        })
    }
}
