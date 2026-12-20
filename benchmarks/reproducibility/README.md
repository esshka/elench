# Reproducibility checks

See [the PR 01 and PR 02 results](results-030.md) for the first measurements.

Run from the repository root. Use the released packages in a separate
environment. Keep this environment when you change the workspace version.

```bash
uv venv target/baseline
uv pip install --python target/baseline/bin/python elench-py==0.2.0
cargo install --locked --root target/baseline elench-mcp --version 0.2.0
python -m benchmarks.reproducibility run --mode baseline \
  --python target/baseline/bin/python --mcp target/baseline/bin/elench-mcp \
  --repeat 10 --out benchmarks/runs/baseline-020
```

Use a new output directory for each run. Select one case with `--case B1`.
The default B1 variant replaces the callback body. Repeat with
`--case B1 --b1-change closure` to change only the captured multiplier.
The driver checks the package version in each Python process and the MCP
version during initialization. It writes the fixture digest and command
to `config.json`. Each line of `results.jsonl` describes one trial.

The source log in [cases.json](cases.json) has hand-labeled values and
public reads. The reference rebuilds each prefix without Elench. Only the
source and instructions go to the engine. Each trial uses a new file.
B1 and B3 restart the producer before the second definition. B2 tests
deferred patches and reads the result after each edit.

- B1 changes the multiplier under the same Python name. The fresh result
  is 300. Version 0.2.0 serves 200 without executing the new callback.
  A separate name must give 300.
- B2 switches a selector between equal fields. Check the node ID, reads,
  dirty flags and callback counts after changes to both fields.
- B3 replaces an MCP formula and rolls back. Check the values, current
  context, public reads and generation sequence.

A successful baseline run means the behavior matches the release,
including the known B1 error. `value_mismatches` gives zero-based indices
relative to the clean reference. A changed baseline returns a nonzero
exit status. A wrong hand label or a broken producer aborts the run.
Keep the frozen expectations separate from future strict-mode tests.

## E04 identity checks

The shared [v1 vectors](../../crates/core/src/derivation/v1.tsv) contain
a label, domain, hexadecimal canonical bytes and expected digest. A dash
marks a malformed fixture. The Rust tests include this file at compile
time. The [Python reader](vectors.py) can decode all fixtures with the
standard library. Install the BLAKE3 binding for the independent encoder
and digest checks. The encoder builds the fixtures again in memory and
compares them with the checked-in file. Tests never update the file.

```bash
uv venv target/reader
uv pip install --python target/reader/bin/python blake3==1.0.8
target/reader/bin/python -m benchmarks.reproducibility.e04 \
  --repeat 30 --out benchmarks/runs/e04.jsonl
```

Use a fresh output file. Each trial runs the compiled core tests and
the independent Python implementation in a new directory. The driver
changes the time zone, Python hash seed and Rust test thread count.
The [identity workflow](../../.github/workflows/identity.yml) repeats this
test on four platforms. Transfer of exported locks requires the future
export implementation.

### Canonical value format v1

Each root starts with hexadecimal `45 4c 01`. One tag byte precedes each
value. Lengths and counts use unsigned little-endian 32-bit integers.
The root has depth zero. A value at depth 65 is invalid.

| Tag | Payload |
| --- | --- |
| 0, 1, 2 | Null, false, true. No payload |
| 3, 4 | Signed or unsigned little-endian 64-bit integer |
| 5 | Finite IEEE 754 binary64 in little-endian order. Retain signed zero |
| 6, 7 | Byte length and raw bytes or unchanged UTF-8 text |
| 8 | Count and items in array order |
| 9 | Count and pairs. Each key has a byte length and UTF-8 bytes. Sort by raw key bytes. Reject duplicate keys |
| 10 | Count and distinct items sorted by complete encoded item bytes |

Nested values omit the header. The reader rejects trailing bytes, invalid
UTF-8, unsorted maps and noncanonical sets. In Rust, use `Value::map`
before any conversion that could discard duplicate keys. A JSON adapter
must check numbers before it can round them. No raw JSON import is part
of this codec.

Use BLAKE3 derive-key mode with context `elench derivation <domain> v1`.
The domains are `value`, `spec`, `build`, `record`, `revision` and `lock`.
Hash the complete typed body, including the header. The [Rust types](../../crates/core/src/derivation.rs)
specify field order. The Python fixture constructs the same chain from
a price of 100 to a rendered total of 200. The lock fixture tests the
identity of a body only. It has no portable export schema yet.

A build uses a set of material reads. Assign positions to reads that
observe order or multiplicity. A record also includes the origin and
observed revision, node or producer record. For a transaction that changes
both producer and consumer, identify the producer first. Reference its
node or record in the consumer. Compute the new revision last. A read
of provenance requires the producer record in the build key.
