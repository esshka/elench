---
description: Copy the claude-mem notes of this project into the Elench memory
argument-hint: "[name of the claude-mem project]"
disable-model-invocation: true
---

The name of the claude-mem project, if the user gave one: $ARGUMENTS

Run this command. If there is a name above, add `--project` and the name.

```bash
sh "${CLAUDE_PLUGIN_ROOT}/scripts/run.sh" elench import claude-mem --store .elench/local.redb
```

If claude-mem has no notes for this project, the error gives the names of its
projects. If one is clearly this project, use it. If not, ask the user.

Then tell the user how many notes the memory got. The import does not change
the data of claude-mem.
