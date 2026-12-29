#!/usr/bin/env python3
"""A Model Context Protocol (MCP) server for the Elench engine, on the Python module
`elench`. It has the tools, the resources and the answers of the Rust program
`elench-mcp`, and the same flags and variables. It uses the standard library only.

    python3 elench_mcp.py --mock --store /tmp/elench.redb     # no network call, no API key
    python3 elench_mcp.py --help

Each line of stdin is one JSON-RPC 2.0 message. Each answer is one line of stdout.
"""

import importlib.metadata
import json
import math
import os
import sys
import time

PROTOCOL_VERSION = "2025-03-26"

PARSE_ERROR = -32700
INVALID_REQUEST = -32600
UNKNOWN_METHOD = -32601
INVALID_PARAMS = -32602
INTERNAL_ERROR = -32603
UNKNOWN_RESOURCE = -32002

RESOURCES = {"elench://graph/stats": "elench_graph_stats", "elench://rules": "elench_rules", "elench://graph/dirty": "elench_list_dirty"}
LLM_KEYS = ("LLM_API_KEY", "OPEN_ROUTER_API_KEY", "OPENAI_API_KEY")

USAGE = """\
Usage: elench_mcp.py [--store <path>] [--cache <path>] [--local [--strict] | --mock]

An MCP server for the Elench memory engine. It reads JSON-RPC messages from stdin and
writes the answers to stdout.

  --store <path>   The store file. Variable: ELENCH_STORE. Default: elench.redb
  --cache <path>   A file for the answers of the model calls, apart from the store.
                   Variable: ELENCH_CACHE
  --strict         Enable store-scoped locks in local mode.
  --local          Local documents and calculations. No API keys or models.
                   Variable: ELENCH_MODE=local. Default store: elench-local.redb
  --mock           Mock oracles that make no network call, for a test with no API key.
                   Variable: ELENCH_MODE=mock

In HTTP mode, these variables set the two model clients:
  TYPESAFE_API_KEY        The key for Jev (System 1). Necessary if ELENCH_S1_MODEL has
                          no value.
  ELENCH_JEV_MODEL        Default: jev-1.16.0. The server refuses an alias: jev-latest.
  ELENCH_JEV_BASE_URL     Default: https://api.typesafe.ai
  LLM_API_KEY             Necessary. The key for System 2. If it has no value, the
                          server uses OPEN_ROUTER_API_KEY, then OPENAI_API_KEY.
  ELENCH_LLM_MODEL        Necessary. A pinned model id.
  ELENCH_LLM_BASE_URL     Default: https://api.openai.com/v1
  ELENCH_LLM_EXTRA_BODY   A JSON object that goes into each System 2 request.

System 1 with no Jev key, on a server with the OpenAI chat completions API:
  ELENCH_S1_MODEL         A pinned model id. With a value, the server does not use Jev.
  ELENCH_S1_MODE          `jev` or `openai`. Default: `openai` if ELENCH_S1_MODEL has a
                          value, and `jev` if not.
  ELENCH_S1_API_KEY       Default: the key for System 2.
  ELENCH_S1_BASE_URL      Default: the value of ELENCH_LLM_BASE_URL.
  ELENCH_S1_EXTRA_BODY    A JSON object that goes into each System 1 request.

Retrieval with BM25 and embeddings, on a server with the OpenAI embeddings API:
  ELENCH_EMBED_MODEL        A pinned model id. Default: BM25 only. With --mock, each
                            vector is zero, so the order is that of BM25.
  ELENCH_EMBED_API_KEY      Default: the key for System 2.
  ELENCH_EMBED_BASE_URL     Default: the value of ELENCH_LLM_BASE_URL.
  ELENCH_EMBED_DIMENSIONS   The length of each vector. Default: the length that the model gives.
  ELENCH_EMBED_MIN_COSINE   -1 to 1. Default: 0.25. The lowest cosine similarity of a candidate.
  ELENCH_EMBED_RRF_K        0 or more. Default: 60. The constant of Reciprocal Rank Fusion.

Thresholds of the engine (default: the value of the engine):
  ELENCH_EARLY_CUTOFF_THRESHOLD   0 to 1
  ELENCH_UCB_BETA                 0 or more
  ELENCH_CONTEXT_TOP_K            a count
  ELENCH_INGEST_TOP_K             a count
  ELENCH_RECENCY_HALF_LIFE        seconds, more than 0"""

# A copy of crates/mcp/src/tools.json, so that this file works alone. A test compares
# the two.
DEFINITION = json.loads("""
{
  "instructions": "Elench is a memory with versions. It keeps facts, conclusions made from facts (derived memories) and rules. Use it for state that continues after this turn. Examples are a plan that must stay correct when its facts change, facts for a later session, and rules for many turns. Do not use it for a note that only this turn uses. Do the steps in this order: 1. Call `elench_begin_task` with a name for the task. Give this name as `task` in each later call that has this field. The server then records which items you read. 2. Record the facts of a session with one `elench_ingest_batch` call. 3. Before a plan, call `elench_build_context_lock`. Use only the items in `active_nodes`. For one question, call `elench_search`. 4. Record each conclusion or plan with `elench_add_derived`. Give `task`, and in `cited_ids` the ids of the items that the text uses. 5. When a fact changes, record the new fact. Then call `elench_recompute_dirty`. To examine the memory, call `elench_list_dirty`, `elench_list_nodes` and `elench_get_node`. These three tools change nothing.",
  "tools": [
    {
      "name": "elench_begin_task",
      "description": "This tool opens a task with the name that you give. When a later call has this name in `task`, the server records the facts and the derived memories that the call shows you. `elench_add_derived` then uses this list as the sources of a conclusion, so that you cannot forget one. Rules and items in a `replaces` list are not in the list. Use a new name for each task. The list is in memory: after a restart of the server or a call of `elench_rollback`, open the task and read its items again. The result has `task`.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "task": { "type": "string", "description": "A name that no open task has, for example `plan-paris-trip`." }
        },
        "required": ["task"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_ingest_fact",
      "description": "This tool adds one source fact and writes a generation. The engine compares the fact with a small number of older items on the same subject. A fact that it replaces stays in the history, and each derived memory that depends on the replaced fact becomes dirty. A fact with an earlier event time than a fact that it contradicts is the old value, not the update. A fact with less trust does not replace a fact with more trust: it goes into the history, and the edge in `edges` goes from the older item to it. The result has `id`, `generation`, `edges` and `dirtied`. For many facts, use `elench_ingest_batch`.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "text": { "type": "string", "description": "One fact as a full sentence." },
          "source": { "type": "string", "description": "The source of the fact, for example `user` or a file path." },
          "event_time": { "type": "integer", "description": "Unix seconds of the time when the fact became true. Default: the time of the call. With equal trust, the fact with the later event time replaces the other." },
          "trust": { "type": "number", "description": "Trust in the source, 0 to 1. A fact does not replace a fact with more trust. Default: 1." },
          "relate": { "type": "boolean", "description": "`false` adds the fact with no comparison with older items. Default: true." },
          "gen_time": { "type": "integer", "description": "Unix seconds of the generation. Default: the time of the call." },
          "task": { "type": "string", "description": "The name of an open task. The server records each item of the result as read by this task." }
        },
        "required": ["text", "source"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_ingest_batch",
      "description": "This tool adds the facts in their order and writes one generation for all of them. Use it for the facts of one session. Then the store stays small. If one fact gives an error, the engine adds no fact. Facts with the same event time do not replace each other. If a fact and its update are in one batch, give an `event_time` to each of them. The result has `generation` and one entry in `facts` for each fact, with `id`, `edges` and `dirtied`.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "facts": {
            "type": "array",
            "items": {
              "type": "object",
              "properties": {
                "text": { "type": "string", "description": "One fact as a full sentence." },
                "source": { "type": "string", "description": "The source of the fact, for example `user` or a file path." },
                "event_time": { "type": "integer", "description": "Unix seconds of the time when the fact became true. Default: the time of the call. With equal trust, the fact with the later event time replaces the other." },
                "trust": { "type": "number", "description": "Trust in the source, 0 to 1. A fact does not replace a fact with more trust. Default: 1." },
                "relate": { "type": "boolean", "description": "`false` adds the fact with no comparison with older items. Default: true." }
              },
              "required": ["text", "source"],
              "additionalProperties": false
            }
          },
          "gen_time": { "type": "integer", "description": "Unix seconds of the generation. Default: the time of the call." },
          "task": { "type": "string", "description": "The name of an open task. The server records each item of the result as read by this task." }
        },
        "required": ["facts"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_add_derived",
      "description": "This tool adds a derived memory: a conclusion, a plan or a summary that you made from other items. With `task`, its sources are all items that the task read, and the ids in `manifest_ids` are added to them. With no `task`, its sources are the items in `manifest_ids`. When a newer item replaces a source, the derived memory becomes dirty. A dirty derived memory stays out of each context until you call `elench_recompute_dirty`. The result has `id` and `generation`. With `task` or `cited_ids`, it also has `dirty`, `manifest_ids` (the recorded sources) and `cited_ids`. `dirty` is true if a source was replaced and you did not read the replacement.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "text": { "type": "string", "description": "The conclusion as a full sentence." },
          "manifest_ids": {
            "type": "array",
            "items": { "type": "string" },
            "description": "The hexadecimal ids of facts and derived memories that are sources of the conclusion. Necessary if you give no `task`: then give one id or more. With `task`, give only the items that the task did not read. They cannot make the list of the task shorter."
          },
          "cited_ids": {
            "type": "array",
            "items": { "type": "string" },
            "description": "The ids of the sources that the text uses. A context takes only these items with the conclusion. Default: all sources."
          },
          "event_time": { "type": "integer", "description": "Unix seconds of the conclusion. Default: the time of the call." },
          "gen_time": { "type": "integer", "description": "Unix seconds of the generation. Default: the time of the call." },
          "task": { "type": "string", "description": "The name of an open task. All items that it read are sources of the conclusion." }
        },
        "required": ["text"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_recompute_dirty",
      "description": "This tool builds each dirty derived memory again from its current dependencies. To make fewer model calls, give `ids`, for example the `dirty_ids` of a context: then the tool builds only these items and the dirty items that they depend on, and the others stay dirty, unless none of their dependencies changed (`unchanged`). A search uses the old text of a dirty item, so `dirty_ids` can miss an item whose new text answers the query: without `ids`, no item is missed. A new text that means the same keeps the id (`kept`). A new text that means a different thing makes a new item, which replaces the old one (`replaced`). `failed` has each item with no usable answer, as `id` and `error`, and `blocked` has the items that depend on it. These items stay dirty and out of each context: call this tool again to try them again, or record a new conclusion. `unsourced_numbers` has each rebuilt item with a number that none of its sources has, as `id` and `numbers`. Such a number can be a correct calculation or an error: examine it before you use it. The result also has `unchanged` and `generation`, which is null if no item changed.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "ids": { "type": "array", "items": { "type": "string" }, "description": "Ids of dirty derived memories. Default: all of them. An empty list builds nothing again." },
          "gen_time": { "type": "integer", "description": "Unix seconds of the generation. Default: the time of the call." }
        },
        "additionalProperties": false
      }
    },
    {
      "name": "elench_build_context_lock",
      "description": "This tool selects the context for one task: the most useful facts, derived memories and rules. Each selected item is current, and no two selected items contradict each other. The tool changes nothing. `active_nodes` has `id`, `kind`, `text`, `timestamp` (null for a rule) and `replaces` (the items that the item replaced). `dropped_conflicts` has each pair of items that contradict each other, as `kept` and `dropped`. The context leaves out the stale derived memories that the query found. `dirty_ids` has the ones that wait for a rebuild: call `elench_recompute_dirty`, then call this tool again. `contradicted_ids` has the ones that do not agree with a newer fact, or that use such a derived memory. A rebuild does not repair them: examine them with `elench_get_node`, then record a new conclusion.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "compact_state": { "type": "string", "description": "A short description of the current task state. It selects the rules." },
          "query": { "type": "string", "description": "The question or the task. It selects the facts and the derived memories." },
          "max_tokens": { "type": "integer", "minimum": 0, "description": "The token budget of the context. Default: no budget." },
          "now": { "type": "integer", "description": "Unix seconds for the age of an item. Default: the time of the call." },
          "history_depth": { "type": "integer", "minimum": 0, "description": "The number of levels in each `replaces` list. Default: 1." },
          "task": { "type": "string", "description": "The name of an open task. The server records each item of the result as read by this task." }
        },
        "required": ["compact_state", "query"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_search",
      "description": "This tool finds the facts and the derived memories that are most relevant to a question. The best item is first in `items`, and each item has `id`, `kind`, `text` and `timestamp`. No item is replaced or dirty. `dirty_ids` has the derived memories that the search found and that wait for a rebuild: call `elench_recompute_dirty`, then search again. Two items can contradict each other. For a context with no contradiction, use `elench_build_context_lock`. The tool changes nothing in the memory.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "query": { "type": "string", "description": "One question or subject. Name the person or the thing that it is about, for example `kitchen repair of Anna` and not `kitchen repair`. A narrow question gives the conclusion fewer sources." },
          "limit": { "type": "integer", "minimum": 0, "description": "The highest number of items. Default: 15." },
          "task": { "type": "string", "description": "The name of an open task. The server records each item of the result as read by this task." }
        },
        "required": ["query"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_add_rule",
      "description": "This tool adds a rule to the playbook: a general instruction for tasks of one kind. The result has `id` and `generation`.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "text": { "type": "string", "description": "The rule as one instruction." },
          "token_cost": { "type": "integer", "minimum": 0, "description": "The size of the rule in tokens. Default: the number of characters divided by 4, rounded up." },
          "gen_time": { "type": "integer", "description": "Unix seconds of the generation. Default: the time of the call." }
        },
        "required": ["text"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_rules",
      "description": "This tool gives the active rules of the playbook in `rules`, sorted by id. Each rule has `id`, `text`, `trials`, `mean`, `lcb` and `token_cost`. `lcb` is the lower limit of the estimated value of the rule.",
      "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
    },
    {
      "name": "elench_prune_rules",
      "description": "This tool retires the active rules with the lowest `lcb`, `max_rules` at most. It retires only a rule with `min_trials` trials or more and a mean below 0.5. A retired rule stays in the history. No tool of this server gives a rule a trial. The trials come from the rule evolution of the engine (`evolve_rules_step`). The result has `retired` and `generation`, which is null if the engine retired no rule.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "max_rules": { "type": "integer", "minimum": 0, "description": "The highest number of rules to retire." },
          "min_trials": { "type": "integer", "minimum": 0, "description": "A rule with fewer trials stays." },
          "gen_time": { "type": "integer", "description": "Unix seconds of the generation. Default: the time of the call." }
        },
        "required": ["max_rules", "min_trials"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_rollback",
      "description": "This tool moves the head to the generation `target_gen` and loads the state of that generation. The engine erases no generation, so a rollback to a later generation is possible. To go back one change, use the `head_generation` that `elench_graph_stats` gave before that change. Do not calculate the head minus 1: after an earlier rollback, that generation is not the state before the last change. To cancel a rollback, call this tool with the head that `elench_graph_stats` gave before the rollback. The result has `head_generation`.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "target_gen": { "type": "integer", "minimum": 0, "description": "The number of a stored generation." }
        },
        "required": ["target_gen"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_graph_stats",
      "description": "This tool gives the counts of the current state: `head_generation`, `nodes`, `facts`, `derived`, `rules`, `retired`, `edges`, `dirty` (derived memories that wait for a rebuild) and `superseded`.",
      "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
    },
    {
      "name": "elench_cache_stats",
      "description": "This tool gives the counts of the answer cache from the start of the server. `hits` is the number of model answers that the server read from the cache. `misses` is the number of model calls that the server made.",
      "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
    },
    {
      "name": "elench_list_dirty",
      "description": "This tool gives the derived memories that wait for a rebuild in `dirty`, sorted by id. Each one has `id`, `text`, `timestamp`, `manifest_ids` (the items that it uses), `superseded_dependencies` (the items of the manifest that a newer item replaced) and `dirty_dependencies` (the items of the manifest that wait for a rebuild). The tool changes nothing. To build these derived memories again, call `elench_recompute_dirty`.",
      "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
    },
    {
      "name": "elench_get_node",
      "description": "This tool gives all data of one item: `id`, `kind`, `text`, `superseded`, `edges` (each edge has `from`, `to` and `kind`) and `replaces` (the items that the item replaced). A fact also has `source`, `timestamp` and `trust`. A derived memory also has `timestamp`, `dirty` and `manifest_ids`. A rule also has `trials`, `mean`, `lcb`, `token_cost` and `retired`. The tool changes nothing.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "node_id": { "type": "string", "description": "The hexadecimal id of the item." },
          "history_depth": { "type": "integer", "minimum": 0, "description": "The number of levels in the `replaces` list. Default: 1." },
          "task": { "type": "string", "description": "The name of an open task. The server records each item of the result as read by this task." }
        },
        "required": ["node_id"],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_list_nodes",
      "description": "This tool gives a list of items in `nodes`: the newest item first, then in id order. A rule has no time, so the rules come last. Each item has `id`, `kind`, `text`, `timestamp` (null for a rule) and `superseded`. A retired rule is in the list. For all data of one item, call `elench_get_node`. The tool changes nothing.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "kind": { "type": "string", "description": "`fact`, `derived` or `rule`. Default: all kinds." },
          "include_superseded": { "type": "boolean", "description": "`true` adds the items that a newer item replaced. Default: false." },
          "limit": { "type": "integer", "minimum": 0, "description": "The highest number of items. Default: 50." },
          "task": { "type": "string", "description": "The name of an open task. The server records each item of the result as read by this task." }
        },
        "additionalProperties": false
      }
    }
  ],
  "resources": [
    {
      "uri": "elench://graph/stats",
      "name": "Graph stats",
      "description": "The counts of the current state, as `elench_graph_stats` gives them.",
      "mimeType": "application/json"
    },
    {
      "uri": "elench://rules",
      "name": "Active rules",
      "description": "The active rules of the playbook, as `elench_rules` gives them.",
      "mimeType": "application/json"
    },
    {
      "uri": "elench://graph/dirty",
      "name": "Dirty derived memories",
      "description": "The derived memories that wait for a rebuild, as `elench_list_dirty` gives them.",
      "mimeType": "application/json"
    }
  ]
}
""")


# A standalone copy of crates/mcp/src/local.json. The parity test checks it.
LOCAL_DEFINITION = json.loads(r"""
{
  "instructions": "Local structured memory. Use elench_save_note for a decision, a preference, a fix or a fact in words, and elench_search before you work on a subject. Use elench_ingest_document for full records and elench_patch for field changes. Use elench_define to save calculations. For example, multiply two field expressions with op multiply, left and right. Each field expression needs op field, document, record and field. Use elench_recompute_dirty after a change or request recompute in the patch. Read only clean results. No model, shell command or file path is necessary.",
  "tools": [
    {
      "name": "elench_status",
      "description": "Read the current generation and the full graph load state without loading the graph.",
      "inputSchema": {
        "type": "object",
        "properties": {},
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_save_note",
      "description": "Save a decision, a preference of the user, a fix or a fact as text for later sessions. State the value in the title, for example `Sessions are in Redis`. The same title again is a new version of that note. If the text is about saved fields or outputs, name them in `uses`: when one changes, `stale_notes` of a result names this note. If the result has `similar` and one of these notes is an old version of this one, call the tool again with the same text and its ID in `replaces`.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "title": {
            "type": "string",
            "minLength": 1
          },
          "text": {
            "type": "string",
            "minLength": 1
          },
          "kind": {
            "type": "string",
            "enum": [
              "decision",
              "preference",
              "fix",
              "fact"
            ]
          },
          "replaces": {
            "type": "string",
            "minLength": 1
          },
          "uses": {
            "type": "array",
            "description": "Each source is {document, record, field}, {document, record} for all fields of a record, or {output, arg}. A new version keeps the sources if you leave this out. An empty list removes them.",
            "items": {
              "type": "object",
              "properties": {
                "document": {
                  "type": "string",
                  "minLength": 1
                },
                "record": {
                  "type": "string",
                  "minLength": 1
                },
                "field": {
                  "type": "string",
                  "minLength": 1
                },
                "output": {
                  "type": "string",
                  "minLength": 1
                },
                "arg": {
                  "type": [
                    "string",
                    "null"
                  ]
                }
              },
              "additionalProperties": false
            }
          }
        },
        "required": [
          "title",
          "text",
          "kind"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_forget_note",
      "description": "Remove a wrong note from the current memory. The earlier generations keep its text.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "note": {
            "type": "string",
            "minLength": 1
          }
        },
        "required": [
          "note"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_search",
      "description": "Find the notes, records and outputs that have the words of a query, the best first. A note with `changes` has a source that changed after the note was saved: compare it with the new value before you use it. A long value is cut: read it with elench_field.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "query": {
            "type": "string",
            "minLength": 1
          },
          "limit": {
            "type": "integer",
            "minimum": 1,
            "maximum": 50,
            "default": 5
          }
        },
        "required": [
          "query"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_ingest_document",
      "description": "Replace a complete document. Send records as a list with string id fields or as a map by ID. Omitted fields and records are removed. Use patch for a partial change.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "document": {
            "type": "string",
            "minLength": 1
          },
          "records": {
            "oneOf": [
              {
                "type": "object",
                "additionalProperties": {
                  "type": "object",
                  "additionalProperties": true
                }
              },
              {
                "type": "array",
                "items": {
                  "type": "object",
                  "properties": {
                    "id": {
                      "type": "string",
                      "minLength": 1
                    }
                  },
                  "required": [
                    "id"
                  ],
                  "additionalProperties": true
                }
              }
            ]
          }
        },
        "required": [
          "document",
          "records"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_ingest_documents",
      "description": "Replace several complete documents in one generation. Each document is a list of records or a map by ID.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "documents": {
            "type": "object",
            "additionalProperties": {
              "oneOf": [
                {
                  "type": "object",
                  "additionalProperties": {
                    "type": "object",
                    "additionalProperties": true
                  }
                },
                {
                  "type": "array",
                  "items": {
                    "type": "object",
                    "properties": {
                      "id": {
                        "type": "string",
                        "minLength": 1
                      }
                    },
                    "required": [
                      "id"
                    ],
                    "additionalProperties": true
                  }
                }
              ]
            }
          }
        },
        "required": [
          "documents"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_patch",
      "description": "Set fields of one existing record. A null is a value. Set recompute to true for an atomic refresh of all dirty outputs.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "document": {
            "type": "string",
            "minLength": 1
          },
          "record": {
            "type": "string",
            "minLength": 1
          },
          "fields": {
            "type": "object",
            "additionalProperties": true
          },
          "recompute": {
            "type": "boolean",
            "default": false
          }
        },
        "required": [
          "document",
          "record",
          "fields"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_patch_many",
      "description": "Set fields on several existing records in one document. Key updates by record ID. Set recompute to true to refresh in the same transaction.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "document": {
            "type": "string",
            "minLength": 1
          },
          "updates": {
            "type": "object",
            "additionalProperties": {
              "type": "object",
              "additionalProperties": true
            }
          },
          "recompute": {
            "type": "boolean",
            "default": false
          }
        },
        "required": [
          "document",
          "updates"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_list_documents",
      "description": "List the names of the current documents.",
      "inputSchema": {
        "type": "object",
        "properties": {},
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_keys",
      "description": "Read the record IDs of a document.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "document": {
            "type": "string",
            "minLength": 1
          }
        },
        "required": [
          "document"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_field",
      "description": "Read a field. The found flag distinguishes a missing field from a JSON null.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "document": {
            "type": "string",
            "minLength": 1
          },
          "record": {
            "type": "string",
            "minLength": 1
          },
          "field": {
            "type": "string",
            "minLength": 1
          }
        },
        "required": [
          "document",
          "record",
          "field"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_define",
      "description": "Save or replace a formula on a clean graph. The optional arg identifies one output. At least one read is necessary. The result includes the value. To save one rule for all records, leave out arg and write {\"var\":\"arg\"} in place of a record ID. A rule has no value of its own: elench_get calculates each output of the rule on its first read.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "name": {
            "type": "string",
            "minLength": 1
          },
          "arg": {
            "type": [
              "string",
              "null"
            ]
          },
          "formula": {
            "type": "object",
            "required": [
              "op"
            ],
            "properties": {
              "op": {
                "type": "string",
                "enum": [
                  "field",
                  "output",
                  "count",
                  "sum_field",
                  "literal",
                  "add",
                  "subtract",
                  "multiply",
                  "divide",
                  "concat",
                  "select"
                ]
              }
            },
            "description": "Use op field with document, record and field plus an optional default. Use output with name and optional arg. In a rule, record and arg can be {\"var\":\"arg\"}. Use count with document, sum_field with document and field, or literal with value. Arithmetic and concat take left and right formulas. Select takes condition, yes and no formulas."
          }
        },
        "required": [
          "name",
          "formula"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_get",
      "description": "Read an output. If it has no saved value and its name has a rule, this tool calculates the value and saves it. If a field that it needs is absent, `found` is false and `missing` names the field. A stale result gives an error.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "name": {
            "type": "string",
            "minLength": 1
          },
          "arg": {
            "type": [
              "string",
              "null"
            ]
          }
        },
        "required": [
          "name"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_manifest",
      "description": "List the direct inputs recorded by the last calculation.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "name": {
            "type": "string",
            "minLength": 1
          },
          "arg": {
            "type": [
              "string",
              "null"
            ]
          }
        },
        "required": [
          "name"
        ],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_list_outputs",
      "description": "List output keys, dirty flags, saved formulas and rules. The default page has 50 outputs. A null formula requires an application callback.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "offset": {
            "type": "integer",
            "minimum": 0
          },
          "limit": {
            "type": "integer",
            "minimum": 1,
            "maximum": 500
          }
        },
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_list_dirty",
      "description": "List stale outputs in dependency order. `stale_notes` names the notes with a changed source.",
      "inputSchema": {
        "type": "object",
        "properties": {},
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_recompute_dirty",
      "description": "Refresh pending outputs from their saved formulas in one transaction. An output that needs a removed record or field gets no value and does not stop the refresh: `without_value` names these outputs. An error discards the entire refresh.",
      "inputSchema": {
        "type": "object",
        "properties": {},
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_build_context_lock",
      "description": "Select current records and clean results with their direct inputs. This operation loads the full graph.",
      "inputSchema": {
        "type": "object",
        "properties": {},
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_graph_stats",
      "description": "Count graph nodes, edges, historical versions and pending results. Loads the full graph.",
      "inputSchema": {
        "type": "object",
        "properties": {},
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_generations",
      "description": "Read the current head and all available generation numbers.",
      "inputSchema": {
        "type": "object",
        "properties": {},
        "required": [],
        "additionalProperties": false
      }
    },
    {
      "name": "elench_rollback",
      "description": "Select a saved generation with its data, formulas and results. Later generations remain available.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "target_gen": {
            "type": "integer",
            "minimum": 1
          }
        },
        "required": [
          "target_gen"
        ],
        "additionalProperties": false
      }
    }
  ],
  "resources": [
    {
      "uri": "elench://local/status",
      "name": "Local status",
      "mimeType": "application/json",
      "description": "Current generation and graph load state."
    },
    {
      "uri": "elench://graph/stats",
      "name": "Graph statistics",
      "mimeType": "application/json",
      "description": "Node and edge counts."
    },
    {
      "uri": "elench://graph/dirty",
      "name": "Dirty outputs",
      "mimeType": "application/json",
      "description": "Outputs that need a refresh."
    }
  ]
}
""")


def server_version():
    # The wheel uses PEP 440. MCP reports the same SemVer as the Rust binary.
    from elench import elench as native

    return getattr(native, "__version__", None) or importlib.metadata.version("elench-py")


class Fault(Exception):
    """A fault of a request: the JSON-RPC error code and its text."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code, self.message = code, message


class ToolError(Exception):
    """A bad tool call. The caller gets the text in a result with `isError`."""


class ConfigError(Exception):
    pass


def dumps(value):
    """The JSON text of the Rust server: sorted keys, no space, text as UTF-8."""
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False)


def loads(text):
    """Python reads `NaN`, a number that is too large for a float and half of a
    surrogate pair. They are not JSON for the Rust server, so they are an error here
    too: a `ValueError`."""

    def constant(name):
        raise ValueError(name)

    def number(digits):
        value = float(digits)
        if not math.isfinite(value):
            raise ValueError(digits)
        return value

    value = json.loads(text, parse_constant=constant, parse_float=number)
    # Half of a surrogate pair is text for Python, but it has no UTF-8 form.
    json.dumps(value, ensure_ascii=False).encode("utf-8")
    return value


def is_integer(value):
    """A JSON number with no fraction that a 64-bit integer holds. `True` is an `int`
    for Python, but it is not a number."""
    return type(value) is int and -(2**63) <= value < 2**63


CHECKS = {
    "string": (lambda value: type(value) is str, "a string"),
    "boolean": (lambda value: type(value) is bool, "a boolean"),
    "integer": (is_integer, "an integer"),
    "number": (lambda value: type(value) in (int, float), "a number"),
    "array": (lambda value: type(value) is list, "an array"),
    "object": (lambda value: type(value) is dict, "an object"),
}


def check(schema, value, path=""):
    """Checks the arguments of a tool against its input schema. The Rust server
    (crates/mcp/src/schema.rs) has the same checks in the same order."""
    name = f"`{path}`" if path else "the arguments"
    permitted, kind = CHECKS[schema["type"]]
    if not permitted(value):
        raise ToolError(f"{name} must be {kind}")
    if "minimum" in schema and is_integer(value) and value < schema["minimum"]:
        raise ToolError(f"{name} must be {schema['minimum']} or more")
    if type(value) is list:
        for index, item in enumerate(value):
            check(schema["items"], item, f"{path}[{index}]")
    if type(value) is not dict:
        return
    properties, required = schema.get("properties", {}), schema.get("required", [])
    join = lambda key: f"{path}.{key}" if path else key  # noqa: E731
    for key in sorted(value):
        if key not in properties:
            raise ToolError(f"`{join(key)}` is not a field of this tool")
    for key in required:
        if key not in value:
            raise ToolError(f"`{join(key)}` is necessary")
    for key in sorted(value):
        # A client can send `null` for a field that it does not set.
        if value[key] is not None or key in required:
            check(properties[key], value[key], join(key))


def given(arguments, key, default):
    value = arguments.get(key)
    return default if value is None else value


def shown(name, result):
    """The ids of the items that a result shows to the agent. A rule tells how to work, not
    what is true, so it is not a source. An item that a newer item replaced before the
    call is history: the result says so."""
    if name in ("elench_ingest_fact", "elench_get_node"):
        items = [result]
    else:
        lists = {"elench_ingest_batch": "facts", "elench_build_context_lock": "active_nodes", "elench_search": "items", "elench_list_nodes": "nodes"}
        items = result[lists[name]] if name in lists else []
    # Only the ingest tools: a new fact can be the old value of a fact in the graph.
    ingest = name.startswith("elench_ingest")
    replaced = {edge["to"] for item in items if ingest for edge in item["edges"] if edge["kind"] == "supersedes"}
    return {item["id"] for item in items if item.get("kind") != "rule" and not item.get("superseded") and item["id"] not in replaced}


class Server:
    """`engine` is an `elench.Engine`. `clock` gives the Unix seconds for a call that
    gives no time."""

    def __init__(self, engine, clock=lambda: int(time.time()), *, local=False, strict=False):
        self.local = local
        self.definition = LOCAL_DEFINITION if local else DEFINITION
        if local and strict:
            self.definition = dict(LOCAL_DEFINITION, tools=LOCAL_DEFINITION["tools"] + engine.lock_tools())
        self.resources = ({"elench://local/status": "elench_status", "elench://graph/dirty": "elench_list_dirty", "elench://graph/stats": "elench_graph_stats"} if local else RESOURCES)
        self.engine, self.clock = engine, clock
        # The items that each open task read. They are in memory only: after a restart, a
        # call with an old task gives an error, and not a conclusion with lost sources.
        self.tasks = {}

    def handle_line(self, line):
        """The answer to one line, or `None` for a notification."""
        try:
            message = loads(line)
        except ValueError:
            return dumps(failure(None, Fault(PARSE_ERROR, "the message is not correct JSON")))
        if type(message) is list and message:
            answers = [answer for answer in map(self.message, message) if answer is not None]
            return dumps(answers) if answers else None
        answer = self.message(message)
        return None if answer is None else dumps(answer)

    def message(self, message):
        fields = message if type(message) is dict else {}
        method = fields.get("method")
        if type(method) is not str:
            # This server sends no request, so an answer from the client has no use.
            if "result" in fields or "error" in fields:
                return None
            return failure(fields.get("id"), Fault(INVALID_REQUEST, "the message is not a JSON-RPC request"))
        # A message with no id is a notification: it gets no answer.
        if "id" not in fields:
            return None
        try:
            return {"jsonrpc": "2.0", "id": fields["id"], "result": self.request(method, fields.get("params"))}
        except Fault as fault:
            return failure(fields["id"], fault)
        except Exception as error:  # noqa: BLE001 - a fault of this file must not stop the server
            return failure(fields["id"], Fault(INTERNAL_ERROR, f"internal error: {error}"))

    def request(self, method, params):
        if method == "initialize":
            return {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}, "resources": {}},
                "serverInfo": {"name": "elench", "version": server_version()},
                "instructions": self.definition["instructions"],
            }
        if method == "ping":
            return {}
        if method == "tools/list":
            return {"tools": self.definition["tools"]}
        if method == "tools/call":
            name = text_param(params, "name")
            arguments = given(params, "arguments", {})
            try:
                result = self.call_tool(name, arguments)
            except ToolError as error:
                return {"content": [{"type": "text", "text": str(error)}], "isError": True}
            return {"content": [{"type": "text", "text": dumps(result)}], "structuredContent": result, "isError": False}
        if method == "resources/list":
            return {"resources": self.definition["resources"]}
        if method == "resources/read":
            uri = text_param(params, "uri")
            if uri not in self.resources:
                raise Fault(UNKNOWN_RESOURCE, f"unknown resource: {uri}")
            try:
                text = dumps(self.call_tool(self.resources[uri], {}))
            except ToolError as error:
                raise Fault(INVALID_PARAMS, str(error)) from error
            return {"contents": [{"uri": uri, "mimeType": "application/json", "text": text}]}
        raise Fault(UNKNOWN_METHOD, f"unknown method: {method}")

    def call_tool(self, name, arguments):
        """The result of a tool. A bad call is a `ToolError`."""
        tool = next((tool for tool in self.definition["tools"] if tool["name"] == name), None)
        if tool is None:
            raise ToolError(f"unknown tool: {name}")
        try:
            if self.local:
                return self.engine.run_command(name.removeprefix("elench_"), arguments)
            check(tool["inputSchema"], arguments)
            return self.run_in_task(name, arguments)
        except Exception as error:  # noqa: BLE001 - an error of the engine must not stop the server
            raise ToolError(str(error)) from error

    def run_in_task(self, name, arguments):
        task = arguments.get("task")
        if name == "elench_begin_task":
            if task in self.tasks:
                raise ToolError(f"the task `{task}` is already open")
            self.tasks[task] = set()
            return {"task": task}
        # Before the call: a call that writes must not write and then give an error.
        if task is not None and task not in self.tasks:
            raise ToolError(f"the task `{task}` is not open: call `elench_begin_task`, then read its items again")
        result = self.run(name, arguments)
        if task is not None:
            self.tasks[task] |= shown(name, result)
        if name == "elench_rollback":
            # An item that a task read can be out of the graph now.
            self.tasks.clear()
        return result

    def add_derived(self, arguments, event_time, gen_time):
        text, task = arguments["text"], arguments.get("task")
        if task is None and arguments.get("manifest_ids") is None:
            raise ToolError("`manifest_ids` is necessary if you give no `task`")
        manifest, cited = given(arguments, "manifest_ids", []), given(arguments, "cited_ids", [])
        if task is None and not cited:
            return self.engine.add_derived(text, manifest, event_time, gen_time)
        journal = self.tasks.get(task, set())
        result = self.engine.add_conclusion(text, [*manifest, *sorted(journal)], cited, event_time, gen_time)
        # The next conclusion of the task knows these items too.
        journal.update(manifest, cited)
        return result

    def run(self, name, arguments):
        engine = self.engine
        # One time for a call: each default of the call is the same second.
        now = self.clock()
        gen_time = given(arguments, "gen_time", now)
        text = arguments.get("text")
        if name == "elench_ingest_fact":
            event_time = given(arguments, "event_time", now)
            trust, relate = given(arguments, "trust", 1.0), given(arguments, "relate", True)
            return engine.ingest_fact(text, arguments["source"], event_time, gen_time, trust, relate)
        if name == "elench_ingest_batch":
            facts = [{key: value for key, value in fact.items() if value is not None} for fact in arguments["facts"]]
            return engine.ingest_batch([{"event_time": now, **fact} for fact in facts], gen_time)
        if name == "elench_add_derived":
            return self.add_derived(arguments, given(arguments, "event_time", now), gen_time)
        if name == "elench_recompute_dirty":
            return engine.recompute_dirty(gen_time, arguments.get("ids"))
        if name == "elench_build_context_lock":
            return engine.build_context_lock(
                arguments["compact_state"],
                arguments["query"],
                arguments.get("max_tokens"),
                given(arguments, "now", now),
                given(arguments, "history_depth", 1),
            )
        if name == "elench_search":
            return engine.search(arguments["query"], given(arguments, "limit", 15))
        if name == "elench_add_rule":
            # The estimate of the engine: four characters for each token.
            return engine.add_rule(text, given(arguments, "token_cost", -(-len(text) // 4)), gen_time)
        if name == "elench_rules":
            return {"rules": engine.rules()}
        if name == "elench_prune_rules":
            return engine.prune_rules(arguments["max_rules"], min(arguments["min_trials"], 2**32 - 1), gen_time)
        if name == "elench_rollback":
            engine.rollback(arguments["target_gen"])
            return {"head_generation": arguments["target_gen"]}
        if name == "elench_graph_stats":
            return engine.graph_stats()
        if name == "elench_cache_stats":
            return engine.cache_stats()
        if name == "elench_list_dirty":
            return {"dirty": engine.dirty_derived()}
        if name == "elench_get_node":
            return engine.get_node(arguments["node_id"], given(arguments, "history_depth", 1))
        if name == "elench_list_nodes":
            superseded, limit = given(arguments, "include_superseded", False), given(arguments, "limit", 50)
            return {"nodes": engine.list_nodes(arguments.get("kind"), superseded, limit)}
        # A tool of the definition that has no branch here is a fault of this file.
        raise ToolError(f"this server has no code for the tool {name}")


def text_param(params, name):
    value = params.get(name) if type(params) is dict else None
    if type(value) is not str:
        raise Fault(INVALID_PARAMS, f"`{name}` must be a string")
    return value


def failure(id, fault):
    return {"jsonrpc": "2.0", "id": id, "error": {"code": fault.code, "message": fault.message}}


def serve(server, input, output):
    """Reads one message from each line of `input` and writes each answer as one line
    to `output`, until `input` ends. The two are byte streams."""
    for line in input:
        line = line.decode("utf-8", errors="replace")
        if not line.strip():
            continue
        answer = server.handle_line(line)
        if answer is not None:
            output.write(answer.encode("utf-8") + b"\n")
            output.flush()


def parse(arguments, environ):
    """The configuration, from the arguments after the program name and the environment.
    A flag has precedence over its variable. A variable with no text is the same as no
    variable. `--help` gives `None`."""
    variable = lambda name: environ.get(name) or None  # noqa: E731
    store, cache = variable("ELENCH_STORE"), variable("ELENCH_CACHE")
    mode = variable("ELENCH_MODE")
    if mode not in (None, "http", "mock", "local"):
        raise invalid("ELENCH_MODE", mode, "`local`, `mock` or `http`")
    mock = local = explicit_cache = strict = False

    arguments = iter(arguments)
    for argument in arguments:
        if argument in ("--store", "--cache"):
            value = next(arguments, None)
            if not value or value.startswith("--"):
                raise ConfigError(f"{argument} must have a value")
            explicit_cache |= argument == "--cache"
            store, cache = (value, cache) if argument == "--store" else (store, value)
        elif argument == "--strict":
            strict = True
        elif argument == "--local":
            local = True
        elif argument == "--mock":
            mock = True
        elif argument in ("--help", "-h"):
            return None
        else:
            raise ConfigError(f"`{argument}` is not an argument of elench_mcp.py. See --help.")

    if local and mock:
        raise invalid("mode", "--local --mock", "only one mode")
    if not local and not mock:
        local, mock = mode == "local", mode == "mock"
    if strict and not local:
        raise invalid("option", "--strict", "only in local mode")
    if local:
        if explicit_cache:
            raise invalid("option", "--cache", "omitted in local mode")
        settings = {"store": store or "elench-local.redb", "local": True}
        if strict:
            settings["strict"] = True
        return settings

    config = {"store": store or "elench.redb", "cache": cache, "mock": mock, "thresholds": numbers(variable, THRESHOLDS)}
    embed = variable("ELENCH_EMBED_MODEL")
    if mock:
        return dict(config, embed={"model_id": embed}) if embed else config

    def necessary(name):
        value = variable(name)
        if value is None:
            raise ConfigError(f"{name} is necessary. Set the variable, or start the server with --mock.")
        return value

    def optional(**names):
        return {key: variable(name) for key, name in names.items() if variable(name) is not None}

    key = next((variable(name) for name in LLM_KEYS if variable(name)), None)
    mode = variable("ELENCH_S1_MODE") or ("openai" if variable("ELENCH_S1_MODEL") else "jev")
    if mode not in ("jev", "openai"):
        raise invalid("ELENCH_S1_MODE", mode, "`jev` or `openai`")
    if mode == "openai":
        base_url = variable("ELENCH_S1_BASE_URL") or variable("ELENCH_LLM_BASE_URL")
        config["system1"] = {
            "kind": "openai",
            "api_key": variable("ELENCH_S1_API_KEY") or key or necessary("LLM_API_KEY"),
            "model_id": necessary("ELENCH_S1_MODEL"),
            **({"base_url": base_url} if base_url else {}),
            **extra_body(variable, "ELENCH_S1_EXTRA_BODY"),
        }
    else:
        config["system1"] = {
            "api_key": necessary("TYPESAFE_API_KEY"),
            **optional(model_id="ELENCH_JEV_MODEL", base_url="ELENCH_JEV_BASE_URL"),
        }
    if key is None:
        necessary("LLM_API_KEY")
    config["llm"] = {
        "api_key": key,
        "model_id": necessary("ELENCH_LLM_MODEL"),
        **optional(base_url="ELENCH_LLM_BASE_URL"),
        **extra_body(variable, "ELENCH_LLM_EXTRA_BODY"),
    }
    if embed:
        base_url = variable("ELENCH_EMBED_BASE_URL") or variable("ELENCH_LLM_BASE_URL")
        client = {"api_key": variable("ELENCH_EMBED_API_KEY") or key, "model_id": embed, **({"base_url": base_url} if base_url else {})}
        config["embed"] = {**client, **numbers(variable, EMBED_NUMBERS)}
    return config


def extra_body(variable, name):
    """The JSON object of a variable as the key `extra_body`. No value gives no key."""
    text = variable(name)
    try:
        return {} if text is None else {"extra_body": {**loads(text)}}
    except (ValueError, TypeError):
        raise invalid(name, text, "a JSON object") from None


def invalid(name, value, permitted):
    return ConfigError(f"{name} is `{value}`: it must be {permitted}")


# The ranges are those of the Python module and of the Rust server.
THRESHOLDS = (
    ("ELENCH_EARLY_CUTOFF_THRESHOLD", "early_cutoff_threshold", float, lambda value: 0 <= value <= 1, "in [0, 1]"),
    ("ELENCH_UCB_BETA", "ucb_beta", float, lambda value: value >= 0 and math.isfinite(value), "0 or more"),
    ("ELENCH_CONTEXT_TOP_K", "context_top_k", int, lambda value: value >= 0, "a whole number, 0 or more"),
    ("ELENCH_INGEST_TOP_K", "ingest_top_k", int, lambda value: value >= 0, "a whole number, 0 or more"),
    (
        "ELENCH_RECENCY_HALF_LIFE",
        "recency_half_life",
        int,
        lambda value: value > 0,
        "a whole number of seconds, more than 0",
    ),
)
EMBED_NUMBERS = (
    ("ELENCH_EMBED_DIMENSIONS", "dimensions", int, lambda value: 0 < value < 2**32, "a whole number, more than 0"),
    ("ELENCH_EMBED_MIN_COSINE", "min_cosine", float, lambda value: -1 <= value <= 1, "in [-1, 1]"),
    ("ELENCH_EMBED_RRF_K", "rrf_k", float, lambda value: value >= 0 and math.isfinite(value), "0 or more"),
)


def numbers(variable, table):
    out = {}
    for name, key, number, permitted, text in table:
        value = variable(name)
        if value is None:
            continue
        try:
            out[key] = number(value)
        except ValueError:
            raise invalid(name, value, text) from None
        if not permitted(out[key]):
            raise invalid(name, value, text)
    return out


def open_engine(config):
    """The engine of a configuration. The text of an error says what to do if a
    different process has a file."""
    import elench

    def opened(path, make):
        try:
            # The folder of a new store does not always exist.
            os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
            return make()
        except OSError as error:
            raise ConfigError(f"cannot open the store `{path}`: {error}") from error
        except RuntimeError as error:
            if "already open" not in str(error):
                raise ConfigError(f"cannot open the store `{path}`: {error}") from error
            raise ConfigError(
                f"the store `{path}` is open in a different process. One process can have a "
                "store file open at a time. Stop the other process (a second MCP server, a "
                "Python engine or a benchmark), or give a different file with --store."
            ) from error
        except ValueError as error:
            raise ConfigError(str(error)) from error

    if config.get("local"):
        from elench.elench import _SharedLocal

        return opened(config["store"], lambda: _SharedLocal(config["store"], config.get("strict", False)))
    store, values = config["store"], config["thresholds"]
    if config["mock"]:
        return opened(store, lambda: elench.Engine.with_mocks(store, {"embeddings": []} if config.get("embed") else None, values))
    cache = config["cache"] and opened(config["cache"], lambda: elench.ApiCache(config["cache"]))
    return opened(store, lambda: elench.Engine.with_http(store, config["system1"], config["llm"], values, cache, config.get("embed")))


def main(arguments):
    # Stdout has the JSON-RPC answers only. A `print` of a library goes to stderr.
    answers, sys.stdout = sys.stdout.buffer, sys.stderr
    try:
        config = parse(arguments, os.environ)
        if config is None:
            print(USAGE, file=sys.stderr)
            return 0
        engine = open_engine(config)
    except ConfigError as error:
        print(f"elench_mcp.py: {error}", file=sys.stderr)
        return 2
    print(f"elench_mcp.py: ready ({engine!r})", file=sys.stderr)
    serve(Server(engine, local=config.get("local", False), strict=config.get("strict", False)), sys.stdin.buffer, answers)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
