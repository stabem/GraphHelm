---
type: regex
pattern: 'def head_commit\([\s\S]*rev-parse'
target: { source: file, path: gitinfo.py }
---
