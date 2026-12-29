# Dashboard

The dashboard is a web page on your computer. It shows what your agent
remembers, which conclusions are out of date, and which change caused it.
You can open it while the agent works. It makes no model call, and it never
writes to the store.

## Start the dashboard

With the [agent plugin](plugin.md), no installation is necessary: use
`/elench:dashboard` in Claude Code, or [the command for Codex](plugin.md#do-a-test).
For all other setups, obey the steps below.

Install `elench-cli` and `elench-mcp`. Version 0.4.2 and earlier do not have
the dashboard.

```bash
cargo install --locked elench-cli elench-mcp --version 0.4.4
```

Start the MCP server again. Then run the dashboard in the folder of your project. It finds the
memory without an option.

```bash
elench dashboard
```

Open the address that the command shows. The usual address is
`http://127.0.0.1:4766/`. To stop the dashboard, press Ctrl-C.

| Option | Effect |
| --- | --- |
| `--store STORE` | Select the store file. |
| `--port PORT` | Select the port. Without it, the dashboard uses 4766, or a free port if 4766 is in use. |

Without `--store`, the dashboard reads the variable `ELENCH_STORE`. If the
variable has no value, it uses the first of these files that it finds:
`.elench/elench.redb`, `.elench/local.redb`, `elench.redb` and
`elench-local.redb`.

## Try an example

These commands make a small memory with one price and one subtotal. Then the
price changes, but the subtotal is not calculated again.

```bash
elench-mcp --local --store demo.redb <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"elench_ingest_document","arguments":{"document":"orders","records":[{"id":"A","price":100,"units":2}]}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_define","arguments":{"name":"subtotal","formula":{"op":"multiply","left":{"op":"field","document":"orders","record":"A","field":"price"},"right":{"op":"field","document":"orders","record":"A","field":"units"}}}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"elench_patch","arguments":{"document":"orders","record":"A","fields":{"price":110}}}}
JSON
elench dashboard --store demo.redb
```

The page shows "1 of 1 output is out of date" and the cause: the price
changed from 100 to 110.

## Read the page

The page looks for changes every two seconds.

| Part | What it tells you |
| --- | --- |
| The first sentence | How many conclusions are out of date. In local mode, a conclusion is an output, and a fact is a field. |
| The numbers | How many items of each type the memory has. Click a number to see its items. |
| Needs attention | Each problem with its cause. One change that makes ten conclusions stale is one problem. |
| What changed | What each generation added, replaced, made stale or rebuilt. The mark "rolled back" shows a generation that is not a part of the present memory. |
| In memory now | All items, with a search. Click an item to see its sources, its users and its earlier versions. In local mode, the outputs are first, and then each document is a table: a line for each record and a column for each field. |

## Read a formula

The page shows a formula as math. A field has the name
`document.record.field`, for example `orders.A.price × orders.A.units`.

| Text | Meaning |
| --- | --- |
| `sum(orders.fee)` | The sum of the field `fee` of all records of `orders`. |
| `count(orders)` | The number of records of `orders`. |
| `(orders.A.fee or 0)` | The field, or 0 if the field is absent. |
| `if(a, b, c)` | `b` if `a` is true. If not, `c`. |
| `a & b` | The two texts together. |
| `{arg}` | The blank of a rule. |

## Problems that the page shows

| Problem | What to do |
| --- | --- |
| A conclusion is out of date | Tell your agent to call `elench_recompute_dirty`. |
| A newer fact contradicts a conclusion | Tell your agent to examine the conclusion and to add a new one. |
| The source of a note changed | Tell your agent to compare the note with the new value and to save it again. See [the sources of a note](local-mcp.md#sources-of-a-note). |
| An output has no value | A formula needs an absent field. Add the field again, or give the formula a `default`. |
| Two facts disagree | Tell your agent which fact is correct. |
| A number has no source | Examine the number. It can be a correct sum, or the model invented it. |

## Limits

- **Times.** A local store has no clock. Thus the page shows the number of a
  generation and no time.
- **Python programs.** A Python program does not share its store file. The
  dashboard can read the file after the program closes it.
- **Reads of the agent.** The store does not record what the agent read. Thus
  the page cannot show it.
- **Privacy.** The page is available only on your computer, but it has no
  password. Each program on the computer can read it while the dashboard runs.
- **A server that stopped suddenly.** Its store file needs a repair. The
  dashboard repairs a temporary copy, and your file does not change. The next
  start of the server repairs the file itself.
