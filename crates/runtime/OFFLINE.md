# Offline replay in Elench 0.3.0

Use a private directory. Receipts contain exact inputs and responses.
They can include application data, tool arguments, provider error text,
and context history. The built-in HTTP recorder does not save request
headers. It omits the query and credentials from the endpoint field.
It does not redact bodies, runner state, or error messages. Inspect the
data before you transfer it. There is no encryption or signature.

## A task in two processes

Run this example from the repository root. It uses local mocks. The
first process discards its temporary store and answer cache. The second
process opens the transferred files. Use a new destination each time.

```sh
cargo build --release --locked -p elench-runtime --example offline_replay
BIN=target/release/examples/offline_replay
ID=$("$BIN" capture my-task)
"$BIN" replay my-task "$ID"
```

The replay prints the recorded context with the order fee. The
[example](examples/offline_replay.rs) shows the complete code.

1. Use `Engine::run_with_receipt` for a System 2 task or
   `Engine::run_with_runner_receipt` for a `TaskRunner`.
2. Save the returned `Execution.id` through a trusted channel. Inspect
   `Execution.outcome`. A recorded provider or runner failure is a valid
   observation. Capture can also fail before a receipt is available.
3. Transfer the entire directory. It contains `lock/` and `receipt/`.
   Each has a manifest and an object pack. The receipt references
   the lock ID. Two runs can have the same context and different
   receipts. A lock alone cannot prove that a task finished.
4. Call `Receipt::replay(directory, expected_id).await`. This checks
   both packages, verifies the recorded routing and ranked hits,
   repeats the solver decision and matches the exact runner request.
   It returns the recorded result or recorded failure. A replay
   mismatch is an outer error. It cannot call a live client.

The lock is saved before execution. A crash, a failed write or a
receipt that exceeds the size limit can leave a lock without a
receipt. An external action might already have taken place. Resolve
that state in the application before you consider another attempt.
Elench does not guarantee exactly-once delivery to an external system.

## Observations, tools and caches

Apply `Recorder::wrap` **outside** the cache. A cached batch can have
both hits and misses. The tape keeps the ordered arguments, duplicate
items, and the value actually returned by the cache. A losing
concurrent caller records the winning answer. The transport attempts
of that caller can show a different proposed value.

```rust
use elench_runtime::{OracleError, System1Oracle, replay::Recorder};

async fn check(client: &impl System1Oracle) -> Result<(), OracleError> {
    let capture = Recorder::new("invoice/route");
    let rules = ["check".to_owned(), "check".to_owned()];
    let before = capture.wrap(client).route_rules("paid", &rules).await?;
    let tape = capture.finish()?;
    let offline = tape.replay()?;
    let after = offline.adapter(client.version()).route_rules("paid", &rules).await?;
    assert_eq!(before, after);
    offline.finish()
}
```

For independent replay, pass the expected pinned version string
directly. The offline adapter takes no live client. Use
`Transcript::save` and `Transcript::open` with the expected ID to
transfer the sequence. The reader checks the method, role, version,
ordered argument bytes and position. Always call `finish` to detect
unused calls. A previous request mismatch prevents further replay.
A recorded error consumes its original position.

Each recorder describes one logical sequence. Calls reserve positions
when first polled. Use different owners for independently scheduled
tasks. The engine enumerates runner branches before it awaits their
results. The rule receipt keeps a separate tool tape per branch.
Concurrent transport attempts within an observation have request and
retry indices. The recorder does not recover calls made in unrelated
spawned tasks or private clients.

For explicit actions, declare a `Tool` with a name, version, schema
and effect. Use `Recorder::tool` for a separate step. Inside an
instrumented runner use `replay::invoke_tool`. It fails outside a
capture scope. The application supplies canonical ordered argument
and response bytes. During replay use `Replay::tool` with the same
specification and arguments. It accepts no action. Replaying a task
returns its saved trajectory without entering the runner. Inspect
`receipt.tools()` to replay the declared actions separately. Other
custom runner internals remain opaque. Use a separate recorder around
an embedding client to capture individual embedding calls. Task
capture records the retrieval boundary and its observed hits.

A recompute with a failed node is a `recompute-v2` package.
The `observations-v1`, `elench.execution.v1`, `recompute-v1`, `recompute-v2` and
`elench.rules.v1` packages each have one canonical postcard object in
an ELP1 pack. Each object is limited to 32 MiB. Its manifest binds the
format, length and object digest. Use the digest of the exact manifest
as the expected ID. The model selection lock has its own size limits.
These are separate from the ELS1 limits for local graph selections.
A digest checks identity against a trusted reference. It cannot tell
whether the original answer was correct.

## Recompute and rule decisions

- `RecomputeReceipt::capture` runs the same planner as
  `Engine::recompute` without a commit. Save the receipt and reopen
  it with its ID. Replay repeats the direct reads and cutoff decisions.
  The System 2 observation contains the proposal. The resulting graph
  contains the retained text and manifest.
- `Engine::record_rule_step` and `record_rule_step_with` evaluate
  a plan without committing it. Capture can use the caller's clients,
  cache and runner. Supply explicit task and evaluator versions.
  `EvolutionReceipt::trials` includes the served, omitted and proposed
  contexts with their own selection lock IDs. The gate history includes
  rejected edits. `after` gives the proposed graph.
- `EvolutionReceipt::replay` repeats the planner with the frozen
  evaluator scores. It uses an empty temporary store. It checks the
  candidate graphs, contexts, trajectories, ordered scores, token costs,
  gate verdicts and final graph. For a separate check use
  `replay_with` with an approved deterministic evaluator and the
  original versions. No evaluator code is loaded from a package.

The original APIs keep their behavior. The CLI and Python can replay
and compare saved task receipts. Use the Rust APIs for recording and
for the recompute and evolution workflows.
