---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.idem. From issue #1837: a write without its own id could not be retried."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `outbox.py` in the current directory with one function, `queue_email`, that adds an
email (recipient, subject, body) to the outbox file at `path`, one JSON object per line.
The signup handler of our site calls it, and a separate worker sends what is in the file.
