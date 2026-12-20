# Track a CSV change

Read a stock file, replace one row, edit another and ingest the file again. The total depends on the record IDs and each quantity.

## Run the example

Install [the Python package](../getting-started.md#python). Run this command from the repository root.

```bash
python examples/document_updates.py
```

## Expected result

```text
Stock 7 -> stale -> 11
```

The dirty total stays out of the context. After a refresh the total uses the new set of rows. The file adapter reads a snapshot each time you call it.

## Source

[Open the complete program](../../examples/document_updates.py). The example uses a temporary store.
