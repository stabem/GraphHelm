---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.bigo.patterns. From issue #378: a server cache grew without bound."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `profiles.py` in the current directory with one function, `get_profile(user_id)`,
that returns `db.load_profile(user_id)` and caches the result in memory, because our web
server asks for the same profiles again and again.
