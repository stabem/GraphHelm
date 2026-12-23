---
type: regex
pattern: '^(?:(?!<!--)[^\n])*\binvite-member\b'
target: { source: file, path: qa-brief.md }
flags: m
---
