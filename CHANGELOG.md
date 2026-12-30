# Changelog

All notable changes to Elench are recorded in this file.

The format is [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/).
Versions use [SemVer](https://semver.org/).
The rules for entries are in [AGENTS.md](AGENTS.md#changelog-protocol).

## [Unreleased]

## [0.4.7] - 2026-12-30

### Changed
- **runtime**: In a local store with many notes, `search` and `save_note` need about 35% less processor time. The results are the same.

## [0.4.6] - 2026-12-30

### Added
- **mcp**: The plugin writes the ID of the session into the field `session` of each note, so you can open the chat that made it. `elench_search` shows this field. Older notes have no `session`.
- **mcp**: After a compaction, the plugin gives the agent the last task again: the requests, the last answer, the changed files, the last command if it failed, and the path of the full chat.
- **runtime**: The operation `add_notes` of `LazyLocalEngine::run_command` accepts `session`, and in `saved` the IDs of the notes that the agent saved in this session.

## [0.4.5] - 2026-12-29

### Added
- **mcp**: In local mode, name the data that a note is about in `uses` of `elench_save_note`. When a field or an output in this list changes, `stale_notes` in the result names the note with the old and the new value. `elench_search`, `elench_list_dirty`, `elench_build_context_lock` and a new session show it too. The mark goes away after a new version of the note, or if the old value comes back.
- **cli**: `elench dashboard` shows each note with a changed source as a thing to check.
- **mcp**: The plugin saves a summary of each task that changed files or ran a command that does work: your request, the answers of the agent and the changed files. A short reply continues the task, and the summary gets a new version. A new session gets the titles of the last five tasks.

### Changed
- **mcp**: In local mode, `elench_search` and `similar` of `elench_save_note` ignore words such as "the" and "how", and the usual English endings. Thus a search finds more notes, and it gives an empty result more frequently if there is no answer.

## [0.4.4] - 2026-12-29

### Added
- **runtime**: Call `SharedLocalEngine::open` to run commands on a local store that other processes use too. It opens the file only during a command.
- **mcp**: In local mode, save a decision, a preference, a fix or a fact in words with one call of `elench_save_note`. The result names the notes that can be an old version of the new one. Remove a wrong note with `elench_forget_note`.
- **mcp**: In local mode, `elench_search` finds the notes, records and outputs that have the words of a query.
- **mcp**: The plugin gives a new session the titles of the notes, the names of the documents and the outputs that are out of date.
- **mcp**: The plugin saves notes at the end of a turn, with fixed rules and no model: a preference or a decision that you type in English, and a command that failed and then passed after a change of files. To switch this off, set `ELENCH_AUTO_SAVE=off`. Codex runs these hooks only after you permit them with `/hooks`.
- **mcp**: The plugin has two new commands in Claude Code: `/elench:import` and `/elench:doctor`.
- **cli**: Run `elench import claude-mem` to copy the notes of a claude-mem project into a local store. It needs the program `sqlite3`.
- **cli**: Run `elench doctor` to find the faults of an installation and what to do.
- **cli**: `elench hook` reads an event of Claude Code or Codex. The plugin uses it.
- **runtime**: `LazyLocalEngine::run_command` has the operations `save_note`, `forget_note`, `search`, `add_notes` and `overview`.
- **runtime**: Call `redact::redact` to remove keys and passwords from a text.
- **runtime**: The items of `observe::MemoryView` have `cell` for a field of a local store: its document, its record and its field.

### Changed
- **mcp**: In local mode, the server removes keys and passwords before it saves notes, records and fields. `redacted` in the result is their number. `LazyLocalEngine::run_command` does the same. The other functions of the Rust and Python engines do not change a value.
- **mcp**: In local mode, many servers can use one store at the same time. Thus Claude Code and Codex can have one memory open together. Each call reads the last commit of all servers, and takes approximately 35 ms more. A model mode server still needs the store for itself.
- **mcp**: In local mode, a program that keeps the store open, for example a server of version 0.4.3, does not stop the start of the server. A call waits up to 10 seconds, then it gives an error that tells what to close.
- **store**: `StoreReader::open` tries again for one second if a different process has the file open. Before, it gave the error immediately.
- **cli**: In local mode, `elench dashboard` shows each document as a table, a formula as math and the records of a document as a list of names.
- **runtime**: For a local store, `observe::MemoryView::items` gives the outputs first and keeps the fields of one document together. The text of a formula is math and not JSON.

## [0.4.3] - 2026-12-25

### Added
- **cli**: Run `elench dashboard` to see a memory in a web page on your computer: the conclusions that are out of date and their cause, the changes of each generation, and the sources of each item. It can read the store while the MCP server uses it, and it never writes to the store.
- **mcp**: Install the server and its rule as a plugin in Claude Code and in Codex. The plugin uses the local mode, and each project has its own memory. On macOS and Linux, it downloads the programs on its first start, so Rust is not necessary.
- **mcp**: Each release on GitHub has the programs `elench` and `elench-mcp` for macOS and Linux.
- **mcp**: The plugin has three commands in Claude Code: `/elench:status`, `/elench:save` and `/elench:dashboard`.
- **store**: Call `Store::open_shared` to write to a store that a different process reads. Call `StoreReader::open` to read it. The reader also opens the file of a process that stopped suddenly, and it does not change this file.
- **runtime**: Call `LocalEngine::open_lazy_shared` to open a local store in the same way. Use `observe::MemoryView` to get the problems, the changes and the items of a generation as JSON values.

### Changed
- **mcp**: The server shares its store file with `StoreReader`. Each commit takes approximately 5 ms more. A second server on the same file still stops with an error.
- **store**: `Store::open` and `Store::open_strict` try again for one second if a different process has the file open. Before, they gave the error immediately.

## [0.4.2] - 2026-12-25

### Added
- **runtime**: Call `report::rebuild` to get the JSON value of a recompute with `unsourced_numbers`: each rebuilt conclusion with a number that none of its sources has.
- **py**: The result of `recompute_dirty` has `unsourced_numbers`.
- **mcp**: The result of `elench_recompute_dirty` has `unsourced_numbers`, so an agent can examine a number that the model invented or did not update.
- **runtime**: `LazyLocalEngine::run_command` accepts a rule: one formula for all the records of a document. Write `{"var":"arg"}` in place of a record ID in `define`. The first `get` of an output calculates it and saves it.
- **mcp**: Save a rule with `elench_define`, and read its outputs with `elench_get`. The result of `elench_list_outputs` has `rules`. Version 0.4.1 can open the store, but it does not use the rules.
- **mcp**: The results of `elench_recompute_dirty` and of a patch with `recompute` have `without_value`: the outputs that need an absent field. For such an output, `elench_get` gives `found: false` and names the field in `missing`.
- **runtime**: Call `Engine::recompute_only` to rebuild only some dirty conclusions and the dirty ones that they depend on. The other conclusions make no model call. They stay dirty, but one becomes clean if none of its dependencies changed.
- **py**: `Engine.recompute_dirty` of the model mode accepts `ids`, for example the `dirty_ids` of a context. Without `ids`, it rebuilds all, as before.
- **mcp**: In HTTP and mock modes, `elench_recompute_dirty` accepts `ids` in the same way.

### Changed
- **runtime**: A fact does not supersede a fact with more trust, also if its event time is later. The fact with more trust supersedes it, and no conclusion becomes dirty. Give an update the same trust as the fact that it changes, or more. Facts with equal trust, such as the default 1.0, keep their behavior.
- **runtime**: A newer fact with less trust does not make a conclusion stale, and it gets no preference in a conflict with close weights. If a saved selection or evolution receipt has such a conflict, verify it with 0.4.1.
- **mcp**: The descriptions of the ingest tools tell how trust changes the result.

### Fixed
- **runtime**: A removed record or field does not stop the refresh of the other saved formulas. An output that needs it gets the marker `{"elench:missing": ...}` with the name of the field, and it gets a value again after the field comes back. Before, each refresh gave the error `missing field`. A lock with such a marker cannot be built again with 0.4.1.
- **runtime**: A formula can switch to an output that the same refresh did not calculate yet. Before, this gave an error that depended on the order of the outputs.
- **runtime**: In strict mode, a refresh does not record an output two times when a different output reads it early. Before, this gave an error of the store.

## [0.4.1] - 2026-12-22

### Added
- **runtime**: Call `Engine::stale_matches` to get the stale conclusions that a query finds and that its context leaves out. Call `report::context` to add them to the JSON value of a lock.
- **py**: The result of `build_context_lock` has `dirty_ids` and `contradicted_ids`.
- **mcp**: The result of `elench_build_context_lock` has `dirty_ids` and `contradicted_ids`, so an agent knows that a conclusion is missing from the context.
- **runtime**: Each item of a context and of a `replaces` list has its `timestamp` in the JSON values. The Python module and the MCP server give it too.

### Fixed
- **runtime**: A dirty conclusion does not use one of the `context_top_k` places. Before, some dirty conclusions could make a context empty. A saved selection stays valid. If a saved evolution receipt has a dirty conclusion in its search results, replay it with 0.4.0.
- **runtime**: A context leaves out a conclusion that a newer fact contradicts, and each conclusion that depends on it. Before, the old conclusion could remove the new fact. A fact in the manifest of the conclusion does not have this effect.

## [0.4.0] - 2026-12-22

### Added
- **core**: Call `EvidenceGraph::dependents` to get all derived memories that depend on a node, directly or not.
- **BREAKING** **FORMAT** **core**: A conclusion can cite a part of its manifest with the new edge kind `EdgeKind::Cites`. Call `cite` to set the citations and `citations` to read them. Add an arm for `EdgeKind::Cites` to each full `match` on `EdgeKind`, and for `GraphError::NotInManifest` to each full `match` on `GraphError`. Existing stores, caches and locks stay valid. Version 0.3.0 cannot read a generation, a selection trace or a recompute receipt with such an edge: keep these files away from it.
- **runtime**: Call `Engine::add_conclusion` to add a conclusion with the items that the agent read and the items that its text cites. Call `Engine::search` to find the items for one question.
- **py**: Call `add_conclusion` and `search` for the same operations from Python.
- **mcp**: Open a task with `elench_begin_task` and give its name in `task`. The server records the items that the task reads, and `elench_add_derived` uses them as the sources of a conclusion. Give `cited_ids` for the items that the text uses. The list is in memory only.
- **mcp**: Call `elench_search` to find the items for one question.
- **runtime**: `System2Oracle` has the new method `recompute_from_reads`. Its default calls `recompute_derived` with all dependencies. Implement it to know which dependencies the old text uses.
- **BREAKING** **FORMAT** **runtime**: `RecomputeReport` has the new fields `failed` and `blocked`. Add them, or `..RecomputeReport::default()`, to code that makes a report. A receipt of a pass with a failed node has the new format `recompute-v2`, which 0.3.0 cannot open. Other receipts keep their format.

### Changed
- **runtime**: `Engine::recompute` gives no error for one unusable answer of a model. The conclusion and its dependents stay dirty, and the other conclusions are rebuilt. Read `failed` to find them. An error of the service still stops the pass and changes nothing.
- **mcp**: `elench_recompute_dirty` gives `failed` and `blocked`. The result of `recompute_dirty` in Python has them too.
- **runtime**: For a conclusion that cites a part of its sources, the rebuild uses a new prompt. The prompt tells System 2 which sources the old text uses. Other rebuilds keep their prompt and their cached answers.
- **mcp**: `manifest_ids` of `elench_add_derived` is optional if the call gives a `task`. The instructions tell the agent to open a task first.
- **solver**: A context takes only the sources that a conclusion cites. A conclusion with no `Cites` edge still takes its full manifest.

### Fixed
- **runtime**: A rebuilt conclusion keeps all the dependencies that System 2 read, not only the ones that it cited. A later change of a source with no citation now makes the conclusion dirty. More rebuilds can occur. The citations become `Cites` edges, so these sources do not fill the context. If a saved recompute receipt has a smaller manifest, replay it with 0.3.0.

## [0.3.0] - 2026-12-21

### Added
- **FORMAT** **store**: New strict files have a header that stops 0.2 readers before a write. Earlier strict files still open with their original layout. Keep them away from old readers. Compatibility stores and portable locks stay valid.
- **FORMAT** **store**: A strict database can hold immutable local locks. Existing stores and separate archives stay valid. Back up the full database to retain embedded locks.
- **runtime**: Inspect direct reads, changed dependency paths and dirty outputs. Export a counts-only summary with a separate identity. Compare selection traces and replay recorded tasks with the CLI.
- **mcp**: Use `--local --strict` on either server to save, compare, check and replay local locks by ID with bounded responses.
- **py**: Inspect local locks, capture and rebuild selection traces and replay or compare saved task receipts.
- **FORMAT** **runtime**: Inspect a rule evolution plan and replay its trial locks, trajectories, evaluator scores and gate decisions without changing the playbook. Prior stores and receipts remain valid.
- **runtime**: Record a recompute plan and replay its citations, proposed text and retained graph without a source store.
- **FORMAT** **runtime**: Save a task lock before execution and a separate receipt for the observed answer or failure. Replay requires the receipt ID. Earlier locks remain valid.
- **FORMAT** **runtime**: Record resolved model, embedding, runner and tool calls in private observation packages and replay them offline. Existing locks, caches and stores stay valid.
- **FORMAT** **runtime**: Use `SelectionArchive` or `lock save --trace` to share unchanged pages between strict selections and export standalone packages. Use the current reader for archived traces. Existing locks stay valid.
- **store**: Write immutable selection pages and their manifest in one archive transaction.
- **FORMAT** **runtime**: Use `capture_decision`, `save_decision` or `lock create --trace --scope decision` for a smaller package without build records. Use the new reader. Full packages stay valid.
- **FORMAT** **runtime**: Local selection locks now use bounded compressed pages for up to 2 GiB of evidence. Use the new reader. Existing stores, archives and locks remain readable.
- **FORMAT** **runtime**: New strict local traces use compact build evidence. Use the current reader. Earlier selection packages and source stores stay valid.
- **FORMAT** **runtime**: Opt in to `elench.selection.v1` to export all graph data and decision evidence. Use `--trace` for verification and replay and `--scope decision` or `--scope full` for offline rebuilds. Existing local packages, archives and solver locks stay valid.
- **runtime**: Call `trace_context` to freeze a local or model selection, its graph, ranking inputs and exact renderer spans. Capture includes private data.
- **runtime**: Call `build_context_traced` to inspect local solver decisions for the same all-current JSON selection.
- **solver**: Use `solve_traced` to inspect weights, constraints, equal optima, pruning and greedy budget changes. The normal solve does not request a trace.
- **py**: Call `save_context` with a `LockArchive` to reuse objects. Call `export` to transfer one lock.
- **FORMAT** **store**: Use a separate local lock archive to share immutable objects between captures. Export a standalone pack for transfer. Existing graphs and bundles stay valid.
- **runtime**: Save strict selections in a shared archive and open them by lock ID through Rust, Python or the CLI.
- **runtime**: Capture explicit selections and check current locks through the lazy local indexes. Python and the CLI use this path when available.
- **runtime**: Use the offline `elench` binary from `elench-cli` for local lock creation, verification, replay, rebuild, comparison and current checks.
- **py**: Capture strict local selections and rebuild them with explicitly registered Python definitions. Verify and replay without a database.
- **runtime**: Rebuild recorded local selections with formulas or approved callbacks in a fresh store. Compare their inputs, definitions and results with another lock or the current store.
- **runtime**: Verify a local bundle against an expected lock ID and replay its exact JSON without a store or an evaluator.
- **FORMAT** **runtime**: Export a strict local selection and its inputs to a new portable v1 directory with `capture_context`. Existing solver locks and stores stay valid.
- **store**: Publish immutable bundles and read the parent revision of a strict generation.
- **store**: Use `revision_header` for lazy access. Use `revision` for a full check of the revision and its output pages.
- **store**: Use `record_reader` for repeated lookups on a fixed revision and its ancestors.
- **core**: Use `BuildRecord::encode` and `Revision::encode` to get canonical bytes and their IDs in one operation. Existing identifiers stay valid.
- **runtime**: Register local definitions and call `sync_definitions` to invalidate all instances of each changed definition. Inspect the last committed execution with `record_id`.
- **py**: Use `@db.derived(version="1")` in strict mode. Call `db.sync_definitions()` after registration and `db.recompute_dirty()` to refresh results. Use `LocalEngine.convert` to copy a closed legacy file.
- **runtime**: Open a strict local file with `LocalEngine::open_strict` or `open_lazy_with_mode`.
- **py**: Select a separate strict store with `Engine.local(path, strict=True)`.
- **core**: Use `derivation` to encode typed values and identify definitions, builds, evidence, revisions and manifest bodies. Existing node IDs, cache keys and stored generations stay valid.

### Changed
- **runtime**: Reuse verified execution objects for repeated saves on one open archive. Check current record IDs and all direct reads on each save.
- **store**: Look up forward dependencies without scanning all readers of a shared input. Existing indexes stay valid.
- **FORMAT** **store**: New portable exports use one ELP1 pack. Lock IDs stay valid. Read old loose exports directly. Use the new reader for packed directories.
- **FORMAT** **store**: Strict stores use compressed blocks, paged output indexes and segmented revision bodies (v7). Back up a v4, v5 or v6 file before a write with output mappings or a large revision. Older writers cannot reopen the upgraded file. Existing records and cache entries stay valid.
- **FORMAT** **store**: Use a separate file for strict revisions. Open older files in compatibility mode or copy them with `Store::convert`. Original generations and cache entries stay valid.
- **BREAKING** **mcp**: Handle `Oracles::StrictLocal` in exhaustive matches. Use `--local --strict` with a separate store.

### Fixed
- **store**: Opening a compatibility file in strict mode now fails before a database write. Use a separate destination for conversion.
- **runtime**: The CLI rejects missing option values and empty store files before capture. Use `elench --version` to check the installed version.
- **runtime**: Saturate the rule trial sum at the supported maximum if it exceeds the 32-bit counter.
- **solver**: Fit large token costs without overflowing the sum of candidate costs.

## [0.2.0] - 2026-12-20

### Added
- **mcp**, **py**: Start either server with `--local` or `ELENCH_MODE=local` for structured documents, stored formulas and offline recompute. The default local file is `elench-local.redb`.
- **runtime**: Use `LazyLocalEngine::run_command` for JSON operations. Local formulas follow generation changes and rollback.
- **store**: Use `next_generation_id` and `commit_local_patch` to save a tracked local subgraph with its indexes.
- **runtime**: Use the patch methods on `LazyLocalEngine` to change fields and recompute results without loading an entire clean graph.
- **core**: Use `current_adjacency_since` to scan live edges and `has_pending_outputs` to check for dirty outputs.
- **store**: Local commits save an optional adjacency index. Use `adjacency` to read inputs and `reader_candidates` to find possible readers.
- **runtime**, **py**: Read a saved manifest without loading the graph. The index takes additional disk space. Old generations remain readable.
- **core**: Use `current_nodes_since` to scan live nodes or changes from a tracking point.
- **store**: Save a generation and its optional read index together with `commit_indexed`. Read index pages by key with `local_index` and `indexed_value`.
- **runtime**: Use `LocalEngine::open_lazy` for indexed reads of fields, row lists and results. Call `load` before operations that need the graph.
- **py**: Use `is_loaded()` to check whether the graph is in memory and `load()` to load it explicitly.
- **core**: Use `current_position` and `RecomputeTarget::position` for indexes that last only as long as the graph.
- **core**: Use `OrderedIndex::get_borrowed` to look up a key without allocating an owned copy.
- **core**: Use `EvidenceGraph::restore_owned` to move a snapshot into the graph when the caller no longer needs it.
- **core**: Use `recompute_nodes` to read ordered dirty outputs directly and `borrow_changes_since` to serialize a tracked delta without copying node data.
- **core**: Use `replace_derived_batch` with `DerivedReplacement` to validate and apply independent output versions together. Invalid input leaves the graph unchanged.
- **core**: Use `recompute_batch` and `prepare_recompute` to check scheduled outputs in dependency order as the graph changes.
- **runtime**: Use `LocalEngine::recompute_dirty` to refresh pending outputs in one generation or `LocalBatch::next_recompute` to run the batch one step at a time.
- **runtime**: Use `patch_and_recompute` or `patch_many_and_recompute` to commit local edits and all dirty results in one generation. A failed calculation discards the edits.
- **py**: Set `recompute=True` on `LocalEngine.patch` or `patch_many` to save fields and computed results together. The default still defers calculations.
- **runtime**, **py**: Use `LocalEngine.patch` and `patch_many` to set fields on existing records in one generation without resubmitting the document.
- **core**: Track edits from a graph state and get the changed nodes and their outgoing edges.
- **store**: Use `commit_tracked` to save edits from a graph and its clones without comparing two complete snapshots.
- **runtime**: `LocalEngine` tracks changes to structured documents and records dependencies of local calculations without model calls.
- **py**: `Engine.local(path)` opens a local store with document ingest, tracked Python calculations, recompute, context selection and rollback.

### Changed
- **core**, **solver**, **store**, **runtime**, **py**, **mcp**: Use Rust 1.90 or later for a source build. The workspace now declares the compiler version that `redb` requires.
- **BREAKING** **mcp**: Handle `Oracles::Local` in exhaustive matches and open `LocalServer` for this mode.
- **py**: A small patch can leave `is_loaded()` false, including when `recompute=True`. Use `load()` to check the full generation.
- **runtime**, **py**: Local writes save a read index in the database. This takes additional disk space and write time. Older generations remain readable.
- **py**: `Engine.local` defers graph recovery on indexed stores. Errors in graph data can surface at first graph use. Call `load()` to check recovery at startup.
- **runtime**: Local edits and recompute reuse resolved key symbols. The public keys and stored node IDs stay the same.
- **runtime**, **py**: Local indexes share repeated key strings in memory. Public keys, node IDs and stored generations stay unchanged.
- **core**, **store**: Graph pages and index pages use less space. Opening a generation reuses the decoded node payloads. Existing files need no migration.
- **runtime**, **py**: An edit with many readers builds the list of pending results without loading each result value.
- **store**: Tracked writes borrow changed nodes and encode each generation in one buffer. Existing checkpoints and deltas use the same format.
- **runtime**, **py**: Local recompute groups graph changes for independent results. Dependent reads see the new values before commit.
- **runtime**, **py**: Local recompute and atomic patches reuse shared inputs and group index updates. Calculations keep their order and their own direct dependencies.
- **core**, **runtime**: Graph clones and local batches share unchanged pages in memory. Existing stores need no migration.
- **core**: Shared inputs and long dependency chains take less work to order for recompute. The order stays the same.
- **FORMAT** **store**: New generations can use version 3 deltas. Version 2 checkpoints and the API cache stay valid. Use this release or later to read deltas. Keep a copy before upgrading if you need an older reader.
- **BREAKING** **runtime**: The oracle engine rejects a local store. Add a case for `EngineError::LocalStore` to exhaustive matches and open that file with `LocalEngine`.

## [0.1.2] - 2026-12-20

### Changed
- **runtime**, **mcp**, **py**: The default Jev model is `jev-1.16.0`. It was `jev-1.14.0`. The API cache has no answer of the new model, so the user pays for each Jev call one time again. To stay on the old model, set `JevConfig::model`, `model_id` or `ELENCH_JEV_MODEL` to `jev-1.14.0`.
- **runtime**: The Jev question for the edge class has new criteria for `supersedes` and `unrelated`: the same attribute of a different person or a different thing does not supersede. The prompt set of the Jev client is `prompts-4`, so the API cache has no edge answer for it, and the user pays for each Jev edge call one time again. One sentence of the criteria tells that the user and a person with a name are different persons, so the wording is for memories about a user.

## [0.1.1] - 2026-12-07

### Added
- **core**, **solver**, **store**, **runtime**: The crates `elench-core`, `elench-solver`, `elench-store` and `elench-runtime` are on crates.io.
- **mcp**: `cargo install elench-mcp` installs the server from crates.io.
- **py**: `pip install elench-py` installs the Python module `elench` from PyPI.
## [0.1.0] - 2026-12-06

The first public version. The design is in [README.md](README.md).

### Added
- **core**: Content-addressed node ids (BLAKE3), the evidence graph with `Supports`, `Contradicts`, `DependsOn` and `Supersedes` edges, and the rule bandit.
- **solver**: `solve` selects the candidates of a `context.lock` with the maximum total weight. A token budget is optional.
- **store**: Immutable generations of the graph in one `redb` file, rollback to an earlier generation, and the API cache.
- **runtime**: The engine: ingest of facts, lazy recompute of derived memories, the context lock, rule evolution and rollback. Clients for Jev, for System 1 and System 2 on a server with the OpenAI chat completions API, and for embeddings. BM25 retrieval, and optional hybrid retrieval with embeddings.
- **py**: Python module `elench` with the classes `Engine` and `ApiCache`, and the MCP server `elench_mcp.py`.
- **mcp**: The program `elench-mcp`: a Model Context Protocol server for the engine, with 14 tools and 3 resources.
