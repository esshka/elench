# Storage and recovery

A [strict store](reproducible.md) records definitions and inputs.
New strict files start with an Elench header. They can also contain
locks saved by MCP. Back up the closed file and any separate archive
before [migration](release-candidate.md#migrate-and-roll-back).
A [portable context](context-lock.md) can be read without either file.

## Compatibility mode

The compatibility store is one `redb` file with these tables. Local writes use the last two tables.

| Table | Key | Value |
| --- | --- | --- |
| `generations` | generation number (`u64`) | one immutable generation |
| `meta` | `head_generation` | the number of the head generation |
| `api_cache` | `CacheKey` (32 bytes) | the answer bytes of one model call |
| `local_values_v1` | generation and page | local values, missing markers and dirty flags |
| `local_links_v1` | generation and page | local input keys and possible readers |

A generation holds the graph, an optional `ContextLock`, the number of its
parent and a timestamp. The caller gives the timestamp: the store has no
clock. The engine stores no `ContextLock`: `build_context_lock` gives the lock
to the caller.

The first generation is a full version 2 checkpoint. Up to 31 version 3
deltas can follow a checkpoint on a branch. The next write makes another
checkpoint. A delta stores the changed nodes and their complete outgoing
edge lists, including replacements of old manifests. The nodes and edges
are sorted by ID. Each delta has a depth byte, a `postcard` payload and
a BLAKE3 checksum. A read follows parent IDs to the checkpoint and merges
the latest changes before validating the graph.

Version 2 generations and API cache entries remain usable without migration.
Older releases cannot read version 3 deltas. Keep a copy before the first
write if an older release must still open the file.

## Commit and rollback

- `commit_generation` writes a new generation and makes it the head. Its
  number is one more than the highest stored number, so a number is never
  used again. Its parent is the head at that time.
- The model engine uses `commit_tracked`. Full local writes use
  `commit_indexed`. A small local patch can use `commit_local_patch`
  to save a subgraph. After a tracked commit, the graph
  and its clones track edits from that generation. The store checks the
  parent ID and the graph's in-memory identity before using the edits.
  For an unrelated graph, the store compares snapshots. If the caller
  removed a node, it writes a checkpoint.
- `rollback` moves the head to an earlier generation, as a Nix rollback does.
  It erases nothing. The later generations stay readable, and a rollback to
  them is possible.

## API cache

- The key is `blake3(model_version, canonical_payload)`, with its own type
  `CacheKey`. A repeated experiment makes no new API calls.
- The first value for a key stays. A second put for the same key changes
  nothing, so a repeated run reads the same answer.

## Read a store that a server uses

- `Store::open` and `Store::open_strict` lock the file for one process.
- `Store::open_shared` permits one writer and many readers. The MCP server uses
  it. Each commit takes approximately 5 ms more.
- `SharedLocalEngine` lets many writers take turns: it opens the store only
  during a command. The MCP server uses it in local mode. Each command takes
  approximately 35 ms more, and longer if it loads a large graph.
- `StoreReader` reads the file and never writes to it. If a process stopped
  suddenly, the reader repairs a temporary copy and reads the copy. The
  [dashboard](dashboard.md) uses this type.

## Write costs

Each write is one durable commit. Times in a release build, on one development
computer:

| Operation | Time |
| --- | --- |
| `cache_put`, 2 kB value | 6 ms |
| `commit_generation`, 6 nodes | 6 ms |
| `commit_generation`, 2000 nodes | 33 ms |
| `generation` (read and restore), 2000 nodes | 4 ms |

See the [scale results](performance.md) for local operations. Read the
[upgrade notes](migration.md) before opening an old file for writes.
