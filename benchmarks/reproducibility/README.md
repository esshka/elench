# Reproducibility checks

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
