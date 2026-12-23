---
type: regex
pattern: '^[^#\n]*name["'']?:[ \t]*["''/]?[^,}#\n]*(?:[Dd]ecisions?\b|[Nn]eeds? [Yy]ou|[Ll]ast [Uu]pdated)'
target: { source: file, path: inbox.journey.yaml }
flags: m
match: not_contains
---
