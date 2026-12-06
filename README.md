# Elench

Elench is a deterministic memory and context engine for LLM agents. When a fact
changes, it rebuilds the conclusions that came from that fact. Before each model
call, it selects a context with no conflict and records it.

This branch holds the announcement page only: <https://esshka.github.io/elench/>.
The source code is on the branch
[`main`](https://github.com/esshka/elench/tree/main), with the full benchmark
report in the folder `benchmarks/`. To ask for a pilot, open an issue.
