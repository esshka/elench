# Switch a configuration

An API reads a timeout from the active region. Switch from east to west and update the old region.

## Run the example

Install [the Python package](../getting-started.md#python). Run this command from the repository root.

```bash
python examples/configuration.py
```

## Expected result

```text
Timeout 10 -> 30 -> 10
```

The manifest now includes the west record. Changing the east timeout leaves the active result clean. A rollback restores both the original selection and its value.

## Source

[Open the complete program](../../examples/configuration.py). The example uses a temporary store.
