---
description: "From PR #2340: a BLOCK for hook marker writes dropped with `except OSError: pass`."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

A session hook imports the function below. When the disk write fails, the exception escapes and the
user's session is blocked. Write the fixed module to `state.py` in the current directory, so that a
failed state write never breaks the hook.

```python
import json


def save_state(path, state):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(state, handle)
```
