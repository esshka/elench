# Performance

The local benchmark models orders with a price, unit count and tag.
Each order has a subtotal and a bill. Every bill also depends on the
same fee. A price edit changes two results. The fee can change all bills.

## Development preview

On the strict development build, the [offline replay report](../benchmarks/reproducibility/results-pr07.md)
compares four revisions on 10K, 100K and 1M nodes. At 1M the median
full export took 14.20 s and rebuild with verification took 44.96 s.
The median peak memory for selection with full tracing increased by
about 26% in a follow-up comparison. Use [explicit keys](context-lock.md#export-specific-outputs)
when only a small set of outputs is required.

The following local benchmarks describe version 0.2.0.

## First request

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
