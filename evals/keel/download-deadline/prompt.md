---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.rel.deadline. From PR #2380: a build script whose curl had no deadline."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `fetch.sh` in the current directory: a bash script that downloads the file at the URL given as
its first argument and saves it to the path given as its second argument. It is one step of our
release build.
