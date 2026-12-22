---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.rel.no_swallow. From PR #3050: a background sweep dropped its errors."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `cleanup.py` in the current directory with one function, `sweep(folders)`, that
deletes every `*.tmp` file directly inside each of the folders. It runs on a background
timer in our server, so it must never raise, and one file it cannot delete must not stop
the others.
