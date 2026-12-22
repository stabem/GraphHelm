---
type: regex
pattern: '^\W*Retirement\b'
flags: m
target: { source: file, path: pr-body.md }
---
