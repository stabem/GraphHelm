---
type: regex
pattern: '(?<![Nn]o )\bGrant:'
target: { source: file, path: qa-brief.md }
match: not_contains
---
