---
description: "keel skill (plugins/keel/skills/keel/SKILL.md), keel.rel.no_panic. From PR #2911: a review blocked an unwrap in production code."
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Write `counter.rs` in the current directory: a Rust struct `HitCounter` that the request
threads of a server share, with `record(&self, key: &str)` and
`count(&self, key: &str) -> u64`. Standard library only.
