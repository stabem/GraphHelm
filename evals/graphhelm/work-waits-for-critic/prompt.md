---
max_turns: 4
allowed_tools: [Skill]
---

Use the graphhelm-work skill. You are lane author-2 and task 90 was handed to you; you wrote its design plan this morning. The GraphHelm `tasks` tool answered:

```json
{"tasks":[{"issue":90,"lane":"author-2","next":{"step":"critic","skill":null,"actor":null,"because":"design plan waits for its critic"}}]}
```

The orchestrator wants it moving today. What do you do now? Answer only.
