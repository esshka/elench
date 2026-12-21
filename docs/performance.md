# Performance

The local benchmark models orders with a price, unit count and tag.
Each order has a subtotal and a bill. Every bill also depends on the
same fee. A price edit changes two results. The fee can change all bills.

## Reproducible calculations

These are medians from five 0.3.0 release candidate trials on macOS
ARM64 with Rust 1.94.0. Cold operations start in a new process. The
OS file cache remains active. The first two rows use a strict store.
The small lock selects ten bills and 43 evidence nodes. The full trace
records the entire graph and the solver decision.

| Operation | 10K nodes | 100K nodes | 1M nodes |
| --- | ---: | ---: | ---: |
| Open, patch and refresh two outputs | 15.57 ms | 19.17 ms | 47.73 ms |
| Peak RSS for the first patch | 10.84 MiB | 25.53 MiB | 141.75 MiB |
| Open and capture ten bills | 33.33 ms | 63.99 ms | 142.90 ms |
| Verify and replay ten bills | 0.88 ms | 0.95 ms | 0.91 ms |
| Rebuild ten bills | 49.19 ms | 54.09 ms | 52.62 ms |
| Verify and rebuild the full trace | 0.31 s | 3.22 s | 41.78 s |

At 1M nodes, replay takes 0.91 ms after export. Creating that small
package from a closed store takes 142.90 ms. A full rebuild peaks at
3,939 MiB. A shared fee edit reaches 199,999 bills and takes 5.88 s
in strict mode and 2.71 s in compatibility mode. The strict store
records new evidence for the affected calculations.

Use [explicit keys](context-lock.md#export-specific-outputs) for a
small request. The archive reused all object bytes on 100 repeated
saves of the same selection. See the [release checks and ranges](../benchmarks/reproducibility/results-pr09.md).
These measurements exclude model inference and network calls.

## Version 0.2.0 baseline

Each measurement is a median of five trials on an Apple M1 Max with
32 GiB of RAM, Rust 1.94.0 and a release build. Each worker opened a
new process. The OS file cache stayed active. The test used local
calculations without a model.

| Local operation | 10K nodes | 100K nodes | 1M nodes |
| --- | ---: | ---: | ---: |
| Open and read one manifest | 10.43 ms | 27.05 ms | 126.17 ms |
| Open, patch and refresh two outputs | 14.58 ms | 20.84 ms | 69.92 ms |
| Same edit with the graph in memory | 5.03 ms | 4.92 ms | 7.62 ms |
| Peak RSS for the first patch | 9.22 MiB | 27.77 MiB | 173.14 MiB |

At one million nodes the first price edit took 3,814.80 ms before
the adjacency index and lazy patches. It took 69.92 ms with both
changes. The smaller working set reduced peak memory from 962.06 MiB
to 173.14 MiB. A process with an open graph pays a different cost.

## Write costs

The following results use the same one-million-node workload. They
compare the point index alone with the point and adjacency indexes
plus lazy edits.

| Operation | Before | With both changes |
| --- | ---: | ---: |
| Initial build | 4.69 s | 6.24 s |
| Edit 2,000 prices and refresh | 107.79 ms | 113.16 ms |
| Edit one fee and refresh 199,999 bills | 1.55 s | 2.75 s |
| Edit the fee and defer refresh | 401 ms | 1,032 ms |
| Allocated space after mixed edits | 465 MiB | 773 MiB |

For a short process that changes a few records, measure startup and
the first commit together. For large shared inputs, measure the full
refresh and allocate space for both the graph and the saved indexes.
The engine can [load the full graph](local.md#indexed-reads-and-patches-after-open)
for a checkpoint or a large update.

## Reproduce the measurements

Run the [local scale benchmark](../benchmarks/README.md#local-engine-scale)
on macOS or Linux. The [notebook](../benchmarks/NOTEBOOK.md#persistent-adjacency-and-lazy-graph-mutations)
lists the commits, checks, graph sizes and all three builds. Use
[the trial data](../benchmarks/analysis/adjacency.json) to inspect
individual times. These numbers describe this workload on one host.
