# Plugin for Claude Code and Codex

The plugin gives your agent a memory for each project. It starts the
[local MCP server](local-mcp.md) and tells the agent when to use it. No API
key and no model is necessary.

## Install the plugin

The plugin operates on macOS and Linux. On Windows, use WSL.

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
approve the hook. The first start downloads the Elench programs from GitHub
(approximately 8 MB) into `~/.local/share/elench`.

If you added Elench with `claude mcp add` before, remove that server with
`claude mcp remove elench`. Two servers cannot open the same memory.

## Do a test

Ask your agent to call `elench_status`. The answer must have the mode
`local`. Then give it these three tasks, one at a time:

1. Save order A in Elench: the price is 100, and there are 2 units.
2. Define the subtotal in Elench as price multiplied by units.
3. Change the price to 110 in Elench, and read the subtotal again.

The subtotal changes from 200 to 220. Open the [dashboard](dashboard.md) to
see the change: use `/elench:dashboard` in Claude Code. In Codex, run this
command in the folder of your project.

```bash
sh ~/.codex/plugins/cache/elench/elench/*/scripts/run.sh elench dashboard --store .elench/local.redb
```

## What the plugin adds

| Part | Effect |
| --- | --- |
| MCP server | The agent gets the [tools of the local mode](local-mcp.md#operations). |
| Hook | When a session starts, the agent gets [one rule](../plugin/rules/AGENTS.md): when to use the tools. |
| Commands | You get three [commands](#commands) in Claude Code. |

## Commands

These commands are for Claude Code. In Codex, ask for the same thing in words.

| Command | Effect |
| --- | --- |
| `/elench:status` | Shows what is in the memory and what is out of date. It changes nothing. |
| `/elench:save` | Saves the facts of the session. To save one thing only, write it after the command. |
| `/elench:dashboard` | Starts the [dashboard](dashboard.md) and gives you its address. |

## The memory file

Each project has its own memory, in `.elench/local.redb`. The project is the git
repository that contains the folder of the session. If there is no repository,
the project is that folder. The server makes this file when the session starts, also if the agent
saves nothing.

- **Git.** The memory can have private data. Thus the plugin puts a `.gitignore`
  file into a new `.elench` folder, and git ignores the folder.
- **Subfolders.** A session in a subfolder of a repository uses the memory of
  the repository. Each git worktree has its own memory.
- **Many sessions.** Claude Code and Codex can use the memory of a project at
  the same time. Each session sees the changes of the others. If two sessions
  replace the same document, the last one stays. To change some fields only,
  the agent uses a patch, and no other field changes.
- **One project only.** By default, Claude Code uses the plugin in all your
  projects. For the present project only, add `--scope local` to
  `claude plugin install`.

## Update the plugin

An update of the plugin also updates the programs, on the next start.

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

This does not erase the memory files or the programs in
`~/.local/share/elench`. If you used `--scope local`, add it to
the Claude Code command.

```bash
claude plugin uninstall elench@elench
```

```bash
codex plugin remove elench@elench
```

## If each Elench call gives an error

A program can keep the memory open for itself: a server of version 0.4.3 or
earlier, or a Python program. Close this program. After an update of the plugin,
start all sessions of the project again.

## If the agent has no Elench tools

| Cause | Action |
| --- | --- |
| The first download was not complete | Wait one minute, then start a new session. |
| There is no program for your computer, or no connection to GitHub | Install Rust 1.90 or later, a C++ compiler and libclang. Run `cargo install --locked elench-cli elench-mcp`, then start a new session. The plugin uses the programs on `PATH` if it cannot download its own. |
| The session started before the installation | Start a new session. |

For other agents and for the HTTP mode, see the
[plugin folder](../plugin/README.md).
