# Keep an agent plan current

A travel plan uses the city of an office. Save a formula, shut down the server and change the city in a new MCP session.

## Run the example

Install [the MCP server](../getting-started.md#mcp-client) and put it on PATH. The script uses the Python standard library. Run this command from the repository root.

```bash
python examples/agent_memory.py
```

## Expected result

```text
Train to Paris -> Train to Berlin
```

Both sessions open the same temporary file. The second process uses the stored formula and refreshes the plan in the same generation as the edit. The client sends JSON-RPC over standard input.

## Source

[Open the complete program](../../examples/agent_memory.py). The example uses a temporary store.
