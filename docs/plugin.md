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
| Start hook | A new session gets [one rule](../plugin/rules/AGENTS.md) and [the titles of the notes](#the-start-of-a-session). |
| Other hooks | At the end of a turn, the plugin saves [automatic notes](#automatic-notes). |
| Commands | You get five [commands](#commands) in Claude Code. |

## The start of a session

A new session gets a short list, a maximum of approximately 400 tokens for the titles:

- the titles of the decisions and preferences, the newest first, then the other
  notes that an agent saved, then the imported decisions
- the titles of the last five tasks
- the names of the other documents
- the outputs that are out of date

The agent finds the text of a note, and all notes that are not in the list, with
`elench_search`.

## After a compaction

A compaction replaces a long chat with a short summary, and a detail can go
away. After it, the agent gets the list above again. It also gets a record of the
last task with work:

- the first request and the last three requests
- the last answer of the agent
- the changed files, and the last command if it failed
- the path of the file that has the full chat

The hooks recorded this during the session, so no model writes it. If
`ELENCH_AUTO_SAVE` is `off`, there is no record.

## Automatic notes

The agent saves notes itself with `elench_save_note`. The hooks save four more
types of notes. They use fixed rules and no model, and nothing leaves your
computer.

| Note | When it is saved |
| --- | --- |
| Preference | You type an order for all subsequent work, for example "always use pnpm" or "use pnpm, not npm". |
| Decision | You type a decision, for example "we decided to keep Redis" or "let's go with Postgres". |
| Fix | A command failed, files changed, and the same command passed. The note has the error, the files and the last answer of the agent. |
| Summary | A task changed files or ran a command that does work. The note has your request, the answers of the agent and the changed files. It also tells if the last command failed. |

The rules for preferences, decisions and fixes save nothing if there is a doubt:
a question, "for now", or a long or pasted text gives no note. They know only
English. If the agent saved a note in the same turn, they save nothing.

A summary operates in all languages. A short reply, for example "yes" or "do it",
continues the task before it, and so does a message that you type while the agent
works. Then the summary gets a new version. A question with no work gives no
summary.

- **Find the chat of a note.** At the end of a turn, the plugin writes the ID of the session into the notes
  of this turn, also into the notes that the agent saved. Ask for the `session` of
  a note. Then open the chat with `claude --resume ID` or `codex resume ID`. The
  agent program can erase an old chat, and then the ID finds nothing.
- **Correct a note.** Tell the agent to remove or replace it. An automatic note
  that you removed does not come back.
- **Private data.** The hooks write your prompts, the last answer of each turn,
  your commands and the names of changed files into `.elench/journal`, with the known
  [secrets](local-mcp.md#secrets) removed. Only your user can read these files.
  The plugin erases them after seven days.
- **Switch it off.** Set the variable `ELENCH_AUTO_SAVE` to `off`. Then the
  hooks write nothing, and a new session still gets the list of notes. Notes get
  no `session`.
- **Codex.** Codex runs a hook only after you permit it. Use `/hooks`.

## Import from claude-mem

If you have notes in claude-mem, copy the notes of one project. In Claude Code,
use `/elench:import`. In Codex, run this command in the folder of your project.

```bash
sh ~/.codex/plugins/cache/elench/elench/*/scripts/run.sh elench import claude-mem --store .elench/local.redb
```

The name of the folder is the name of the claude-mem project. For a different
name, add `--project NAME`. The command needs the program `sqlite3`, which macOS
has. It does not change the claude-mem data.

A decision stays a decision, a `bugfix` becomes a fix, and each other type
becomes a fact. Notes of the type `sensitive` are not copied. You can import
again at any time: a title that the memory has or had is not added.

## Commands

These commands are for Claude Code. In Codex, ask for the same thing in words.

| Command | Effect |
| --- | --- |
| `/elench:status` | Shows what is in the memory and what is out of date. It changes nothing. |
| `/elench:save` | Saves the facts of the session. To save one thing only, write it after the command. |
| `/elench:import` | Copies the notes of this project [from claude-mem](#import-from-claude-mem). |
| `/elench:doctor` | [Finds the faults](#if-the-agent-has-no-elench-tools) of the installation. |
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

First, use `/elench:doctor` in Claude Code. In Codex, run this command in the
folder of your project:

```bash
sh ~/.codex/plugins/cache/elench/elench/*/scripts/run.sh elench doctor --store .elench/local.redb
```

Each line with `FAULT` tells what to do. If the command does not start, use this
table.

| Cause | Action |
| --- | --- |
| The first download was not complete | Wait one minute, then start a new session. |
| There is no program for your computer, or no connection to GitHub | Install Rust 1.90 or later, a C++ compiler and libclang. Run `cargo install --locked elench-cli elench-mcp`, then start a new session. The plugin uses the programs on `PATH` if it cannot download its own. |
| The session started before the installation | Start a new session. |

For other agents and for the HTTP mode, see the
[plugin folder](../plugin/README.md).
