---
type: regex
pattern: '[Ii]nvite [Tt]eammate|[Ii]nvitation [Ss]ent|[Rr]enamed'
target: { source: file, path: qa-brief.json }
match: not_contains
---
