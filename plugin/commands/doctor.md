---
description: Find and repair the faults of the Elench installation
disable-model-invocation: true
---

Run this command:

```bash
sh "${CLAUDE_PLUGIN_ROOT}/scripts/run.sh" elench doctor --store .elench/local.redb
```

Show its lines to the user. For each line with `FAULT`, do the action that the
line gives, if it changes only this project. If the action changes more, tell
the user what to do. If there is no fault, say so in one line.
