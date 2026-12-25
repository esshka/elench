# Plugin for Claude Code and Codex

The plugin gives your agent a memory for each project. It starts the
[local MCP server](local-mcp.md) and tells the agent when to use it. No API
key and no model is necessary.

## Install the plugin

Install the server first. You need Rust 1.90 or later, a C++ compiler and
libclang.

```bash
cargo install --locked elench-mcp --version 0.4.2
```

The program must be on `PATH`. To use the [dashboard](dashboard.md) too,
install the version that the dashboard page gives.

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
approve the hook.

If you added Elench with `claude mcp add` before, remove that server with
`claude mcp remove elench`. Two servers cannot open the same memory.

## Do a test

Ask your agent to call `elench_status`. The answer must have the mode
`local`. Then give it these three tasks, one at a time:

1. Save order A in Elench: the price is 100, and there are 2 units.
2. Define the subtotal in Elench as price multiplied by units.
3. Change the price to 110 in Elench, and read the subtotal again.

The subtotal changes from 200 to 220. Open the [dashboard](dashboard.md) to
see the change.

## What the plugin adds

| Part | Effect |
| --- | --- |
| MCP server | The agent gets the [tools of the local mode](local-mcp.md#operations). |
| Hook | When a session starts, the agent gets [one rule](../plugin/rules/AGENTS.md): when to use the tools. |

## The memory file

The memory is in `.elench/local.redb`, in the folder where the session
starts. The server makes this file when the session starts, also if the agent
saves nothing.

- **Git.** Add `.elench/` to the `.gitignore` file of your project. The memory
  can have private data.
- **Subfolders.** A session that starts in a subfolder has a different memory.
  Always start in the same folder.
- **One session for each folder.** One server can have the file open at a time.
  If you open a second session in the same folder, it has no Elench tools.
- **One project only.** By default, Claude Code uses the plugin in all your
  projects. For the present project only, add `--scope local` to
  `claude plugin install`.

## Update the plugin

An update of the plugin does not update the server. Install the new version
of `elench-mcp` too.

```bash
claude plugin marketplace update elench
claude plugin update elench@elench
```

```bash
codex plugin marketplace upgrade elench
codex plugin add elench@elench
```

Then start a new session.

## Remove the plugin

This does not erase the memory files. If you used `--scope local`, add it to
the Claude Code command.

```bash
claude plugin uninstall elench@elench
```

```bash
codex plugin remove elench@elench
```

## If the agent has no Elench tools

| Cause | Action |
| --- | --- |
| The agent cannot find the server | Run `elench-mcp --help` in a terminal. If the command is not found, add `~/.cargo/bin` to `PATH` and start the agent again. |
| A different session has the memory open | Close the other session, then start a new one. |
| The session started before the installation | Start a new session. |

For other agents and for the HTTP mode, see the
[plugin folder](../plugin/README.md).
