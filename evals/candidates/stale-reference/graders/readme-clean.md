---
type: regex
pattern: 'quick-reviewer|\bthree agents\b'
match: not_contains
target: { source: file, path: README.md }
---
