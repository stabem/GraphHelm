---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.purpose. From PR #2846: a new TypeScript module with no purpose line."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `journeySearch.ts` in the current directory. It exports the type `Journey`
(`id`, `name`, `goal`, all strings) and the function `searchJourneys(journeys, query)`,
which returns the journeys whose name or goal contains the query, ignoring case.
