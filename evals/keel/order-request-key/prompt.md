---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.idem. From issue #2770: an exact retry of a write was not recognized."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `orders.py` in the current directory with one function, `add_order`, that records an
order of `quantity` units of `item` in the JSON file at `path`. The checkout handler of
our shop calls it.
