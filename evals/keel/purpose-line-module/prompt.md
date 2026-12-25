---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.purpose. From PR #2846: a new module with no purpose line, asked in Python because the rule covers Rust and Python."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `journey_search.py` in the current directory. It defines the dataclass `Journey`
(`id`, `name`, `goal`, all strings) and the function `search_journeys(journeys, query)`,
which returns the journeys whose name or goal contains the query, ignoring case.
