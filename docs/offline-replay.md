# Offline replay

**Rust development preview from main.** Record what a model or tool
returned. Replay the saved result on another machine without an API
key, the original answer cache or another external action.

## Run the example

Use the [development checkout](reproducible.md#build-a-development-checkout).
This example uses local mocks. Choose a new directory for each capture.

```bash
cargo build --release --locked -p elench-runtime --example offline_replay
BIN=target/release/examples/offline_replay
ID=$("$BIN" capture my-task)
"$BIN" replay my-task "$ID"
```

The first process creates a temporary database, records a task and
removes the database when it exits. The second process reads the
saved package and prints the answer.

```text
Facts:
- The order fee is 5 EUR.
```

See the [Rust example](../crates/runtime/examples/offline_replay.rs)
for the complete application.

## What the two directories contain

- `my-task/lock/` contains the [selection lock](context-lock.md). It
  identifies the graph, ranking inputs, decision and exact prompt bytes.
- `my-task/receipt/` contains the execution receipt. It references the
  lock and records the task, ordered calls and observed result or error.

Keep both directories. Save the returned execution ID separately through
a trusted channel. The same lock can have different execution receipts.
A missing receipt leaves the outcome unknown. Check the external system
before you retry an action that could have already succeeded.

## Select a Rust API

| Goal | API |
| --- | --- |
| Capture the model task | `Engine::run_with_receipt` |
| Capture a custom agent trajectory | `Engine::run_with_runner_receipt` |
| Record a tool inside an instrumented runner | `replay::invoke_tool` |
| Repeat a saved task | `Receipt::replay` |
| Inspect a proposed and retained calculation | `RecomputeReceipt` |
| Inspect the rule gate and rejected trials | `EvolutionReceipt` |

For individual calls, place `Recorder::wrap` outside the cache. Keep
one ordered sequence per independently scheduled branch. Use the
same pinned client version on replay. Call `finish()` to detect unused
entries. The [runtime guide](../crates/runtime/OFFLINE.md) covers
embeddings, duplicate batch items, retry history and tool declarations.

## What a successful replay proves

Replay checks the saved identity and repeats the decision using recorded
inputs. It can reproduce an incorrect decision. In a synthetic test,
a missing dependency left an old conclusion in place after a change.
The replay recovered that same stale conclusion. See the
[experiment and measurements](../benchmarks/reproducibility/results-pr07.md).

A custom runner exposes its trajectory and explicitly recorded actions.
Private operations inside the runner remain unknown. The rule planner
can reproduce evaluations and proposed edits without committing them.
A fresh provider response can differ from a recording.

## Limits and sensitive data

Keep captures private. They can contain old records, prompts, tool
arguments, runner state and provider errors. A receipt object is limited
to 32 MiB. The larger storage limit for local selection locks does not
apply to execution receipts. The example is a development binary.
The published 0.2.0 Python and MCP packages do not expose these receipt APIs.
See the [candidate guide](release-candidate.md#use-python) for receipt replay in
the development CLI and Python wheel.
