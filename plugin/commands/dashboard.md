---
description: Open the Elench dashboard for this project
disable-model-invocation: true
---

Run this command in the background:

```bash
sh "${CLAUDE_PLUGIN_ROOT}/scripts/run.sh" elench dashboard --store .elench/local.redb
```

Set the longest time limit that the tool permits. Read its output, and give the
user the address that it shows. Tell the user that the dashboard stops at the
time limit, or when the session ends.
