# Calculate a bill

A customer buys two units at $100 each. The initial fee is $5. Increase the price and then change only the fee.

## Run the example

Install [the Python package](../getting-started.md#python). Run this command from the repository root.

```bash
python examples/orders.py
```

## Expected result

```text
Bill 205 -> 225 -> 230
```

The first patch runs the subtotal and bill functions. The second patch reuses the subtotal. The program checks the processed keys and reads the final bill after it reopens the store.

## Source

[Open the complete program](../../examples/orders.py). The example uses a temporary store.
