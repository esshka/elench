# Elench plugin

Elench is a memory with versions for agents. This plugin gives an agent the
Elench tools through the Model Context Protocol (MCP), and one rule.

The server tells the agent how to use the tools. The order of the steps is in
its instructions, and each tool has its own text. Thus the plugin has no skill.

| File | Content |
| --- | --- |
| `plugin.json` | The manifest |
| `mcp_config.json` | The MCP server `elench`, which runs the program `elench-mcp` |
| `rules/AGENTS.md` | A rule that is always on: when to call the tools |
| `.claude-plugin/plugin.json` | The manifest for Claude Code and Codex |
| `.mcp.json` | The local server for Claude Code and Codex |
| `hooks/hooks.json` | Gives the rule to Claude Code and Codex when a session starts |

## Claude Code and Codex

The plugin for these two agents uses the local mode. It needs no API key and
no model. Install the server first. It must be on `PATH`.

```bash
cargo install --locked elench-mcp --version 0.4.2
```

For Claude Code, run these commands.

```bash
claude plugin marketplace add esshka/elench
claude plugin install elench@elench
```

For Codex, run these commands.

```bash
codex plugin marketplace add esshka/elench
codex plugin add elench@elench
```

Then start a new session in the folder of your project. Codex can ask you to
approve the hook. Each start folder has its own memory, in the file
`.elench/local.redb`. Add `.elench/` to the `.gitignore` file of your project,
because the memory can have private data.

For the HTTP mode, do not install this plugin. Obey sections 1 to 4.

## Local quick start

Use [mcp_config.local.json](mcp_config.local.json) for the local server.
Replace the example path with an absolute path. For a plugin installation,
use that file as `mcp_config.json` in a copy of this folder. The supplied
`mcp_config.json` retains the HTTP setup for existing installations.

```bash
cargo install --locked elench-mcp --version 0.4.2
elench-mcp --local --store .elench/local.redb
```

Stop the manual server before the client opens the same file. For Claude Code, use this command.

```bash
claude mcp add elench -- elench-mcp --local --store "$PWD/.elench/local.redb"
```

Local mode accepts complete snapshots, field patches and stored formulas.
No API key or model is necessary. See [local MCP](../docs/local-mcp.md).
The remaining instructions describe the HTTP and test modes.

## 1. Build the server

There are two servers with the same tools and the same answers. Use one.

**Rust program (recommended).**

```bash
cargo install elench-mcp
```

This puts `elench-mcp` into `~/.cargo/bin`, which must be on `PATH`.

**Python server.** Build the Python module (see the README of the
repository), then use this command where the instructions below have
`elench-mcp`:

```bash
/path/to/elench/crates/py-bridge/.venv/bin/python /path/to/elench/crates/py-bridge/tools/elench_mcp.py
```

## 2. Do a test with no API key

`--mock` makes no network call. The command must print one line with
`"nodes":0`:

```bash
echo '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"elench_graph_stats"}}' \
  | elench-mcp --mock --store /tmp/elench-smoke.redb
```

The mock oracles find no relation between two facts. Thus `--mock` shows
that the tools work, but a new fact replaces no old fact.

## 3. Set the variables

| Variable | Necessary | Content |
| --- | --- | --- |
| `ELENCH_STORE` | No | The memory file. Default: `elench.redb` in the folder where the server starts. Give an absolute path, and use one file for each project. The server makes the folder of the file. |
| `TYPESAFE_API_KEY` | Yes, if the judge model is Jev | The key for Jev, the fast judge model |
| `LLM_API_KEY` | Yes | The key for the writer model. With no value, the server reads `OPEN_ROUTER_API_KEY`, then `OPENAI_API_KEY` |
| `ELENCH_LLM_MODEL` | Yes | A pinned id of the writer model |
| `ELENCH_LLM_BASE_URL` | No | Default: `https://api.openai.com/v1` |
| `ELENCH_S1_MODEL` | No | A pinned id of a judge model on a server with the OpenAI chat completions API. With a value, the server does not use Jev |
| `ELENCH_S1_MODE` | No | `jev` or `openai`: the judge model. Default: `openai` if `ELENCH_S1_MODEL` has a value, `jev` if not |
| `ELENCH_S1_API_KEY` | No | The key for that judge model. Default: the key for the writer model |
| `ELENCH_S1_BASE_URL` | No | The server of that judge model. Default: the value of `ELENCH_LLM_BASE_URL` |
| `ELENCH_S1_EXTRA_BODY` | No | A JSON object that goes into each request to that judge model, for an option that only one server has |
| `ELENCH_EMBED_MODEL` | No | A pinned id of an embedding model on a server with the OpenAI embeddings API. With a value, the server also finds a fact that has the meaning of a text and none of its words. Default: the server compares words only |
| `ELENCH_EMBED_API_KEY` | No | The key for the embedding model. Default: the key for the writer model |
| `ELENCH_EMBED_BASE_URL` | No | The server of the embedding model. Default: the value of `ELENCH_LLM_BASE_URL` |
| `ELENCH_EMBED_MIN_COSINE` | No | The lowest cosine similarity, from -1 to 1, of a fact that the server finds by its meaning. Default: 0.25. The correct value is different for each embedding model |
| `ELENCH_EMBED_RRF_K` | No | The constant of Reciprocal Rank Fusion, 0 or more. Default: 60 |

If you have no key for Jev, set `ELENCH_S1_MODEL`. Do not set
`TYPESAFE_API_KEY`. The answers of a general model are not calibrated as the
answers of Jev are. The configuration for Antigravity has the Jev key only.
With no key for Jev, use the configuration for Claude Code or for Cursor, and
replace `TYPESAFE_API_KEY` with `ELENCH_S1_MODEL`.

`elench-mcp --help` shows all variables.

## 4. Add the plugin to your agent

### Antigravity

```bash
agy plugin install ./plugin
```

Antigravity asks for the four variables of `mcp_config.json` when you enable
the plugin. It loads the rule from this folder.

### Claude Code in the HTTP mode

```bash
claude mcp add elench \
  -e ELENCH_STORE="$PWD/.elench/elench.redb" \
  -e TYPESAFE_API_KEY=... -e LLM_API_KEY=... -e ELENCH_LLM_MODEL=... \
  -- elench-mcp
```

For the rule, add the text of `rules/AGENTS.md` to the `CLAUDE.md` of your
project.

### Cursor

Put this into `.cursor/mcp.json` of your project, with your values:

```json
{
  "mcpServers": {
    "elench": {
      "command": "elench-mcp",
      "env": {
        "ELENCH_STORE": "/absolute/path/to/project/.elench/elench.redb",
        "TYPESAFE_API_KEY": "...",
        "LLM_API_KEY": "...",
        "ELENCH_LLM_MODEL": "..."
      }
    }
  }
}
```

For the rule, add the text of `rules/AGENTS.md` to the `AGENTS.md` of your
project.

Do not put a file with a key into git.

## One process for each store

One process can have a store file open at a time. A second server on the same
file stops with an error that says so. If you have two windows of one project,
give each window a file of its own, or use one window. Stop the server before
a Python engine or a benchmark opens the file.

The [dashboard](../docs/dashboard.md) can read the file while the server runs.
