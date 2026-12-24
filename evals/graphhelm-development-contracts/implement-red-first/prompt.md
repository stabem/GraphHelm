---
max_turns: 8
allowed_tools: [Skill]
---

Use the implement skill. `cache_key` builds the key for a small in-memory cache:

```python
def cache_key(params: dict) -> str:
    return "&".join(f"{name}={value}" for name, value in params.items())
```

Two calls with the same parameters written in a different order get different keys, so the cache misses. Fix it. Reply with what I should do, step by step and in order, with any code. I will run it myself; there is nothing here for you to run or edit.
